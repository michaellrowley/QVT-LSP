use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};

use roxmltree::{Document as XmlDocument, Node};
use url::Url;

use crate::{
    analysis::{
        analyze_document, Diagnostic, Document, ResolvedResource, ResourceKind, ResourceReference,
        Severity, SymbolKind, TokenKind,
    },
    dialect::Dialect,
};

#[derive(Clone, Debug)]
pub(crate) struct ExternalModel {
    pub uri: String,
    pub package_name: Option<String>,
    pub namespace_uri: Option<String>,
    pub classifiers: Vec<ExternalClassifier>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ExternalClassifierKind {
    Class,
    Enumeration,
    DataType,
}

#[derive(Clone, Debug)]
pub(crate) struct ExternalClassifier {
    pub qualified_name: String,
    pub name: String,
    pub kind: ExternalClassifierKind,
    pub super_types: Vec<String>,
    pub features: Vec<ExternalFeature>,
    pub literals: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ExternalFeature {
    pub name: String,
    pub type_name: Option<String>,
    pub is_reference: bool,
    pub lower_bound: Option<i32>,
    pub upper_bound: Option<i32>,
}

#[derive(Default)]
pub(crate) struct ResourceGraph {
    pub documents: HashMap<String, Document>,
    pub models: HashMap<String, ExternalModel>,
    pub imports: HashMap<String, Vec<ResolvedResource>>,
    pub diagnostics: HashMap<String, Vec<Diagnostic>>,
}

pub(crate) fn resolve_resources(
    open_documents: &HashMap<String, Document>,
    workspace_roots: &[PathBuf],
) -> ResourceGraph {
    let mut graph = ResourceGraph {
        documents: open_documents.clone(),
        ..ResourceGraph::default()
    };
    let mut pending = open_documents
        .keys()
        .map(String::as_str)
        .map(str::to_owned)
        .collect::<VecDeque<_>>();
    let mut visited = HashSet::new();

    while let Some(uri) = pending.pop_front() {
        if !visited.insert(uri.clone()) {
            continue;
        }
        let Some(document) = graph.documents.get(&uri).cloned() else {
            continue;
        };
        for reference in document.resources {
            let Some(path) = resolve_resource_path(
                &reference,
                &uri,
                document.dialect,
                workspace_roots,
                open_documents,
            )
            .or_else(|| resolve_namespace_path(&reference.raw, workspace_roots)) else {
                graph
                    .diagnostics
                    .entry(uri.clone())
                    .or_default()
                    .push(unresolved_resource_diagnostic(&reference));
                continue;
            };
            let resource_uri = file_uri(&path);
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();

            if reference.kind == ResourceKind::Model
                || matches!(extension.as_str(), "ecore" | "xmi" | "xml")
            {
                if !graph.models.contains_key(&resource_uri) {
                    match fs::read_to_string(&path)
                        .map_err(|error| error.to_string())
                        .and_then(|text| parse_ecore(&resource_uri, &text))
                    {
                        Ok(model) => {
                            graph.models.insert(resource_uri.clone(), model);
                        }
                        Err(error) => graph.diagnostics.entry(uri.clone()).or_default().push(
                            resource_diagnostic(
                                &reference,
                                "qvt.invalidModelResource",
                                format!(
                                    "Could not load model resource `{}`: {error}",
                                    reference.raw
                                ),
                            ),
                        ),
                    }
                }
                record_resolved_import(
                    &mut graph,
                    &uri,
                    &resource_uri,
                    ResourceKind::Model,
                    &reference,
                );
                continue;
            }

            if graph.documents.contains_key(&resource_uri) {
                record_resolved_import(
                    &mut graph,
                    &uri,
                    &resource_uri,
                    ResourceKind::Module,
                    &reference,
                );
                continue;
            }
            let Some((open_uri, open_document)) = open_document_for_path(open_documents, &path)
            else {
                let text = match fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(error) => {
                        graph.diagnostics.entry(uri.clone()).or_default().push(
                            resource_diagnostic(
                                &reference,
                                "qvt.unreadableResource",
                                format!(
                                    "Could not read imported resource `{}`: {error}",
                                    reference.raw
                                ),
                            ),
                        );
                        continue;
                    }
                };
                match analyze_document(&resource_uri, &text) {
                    Ok(imported) => {
                        graph.documents.insert(resource_uri.clone(), imported);
                    }
                    Err(error) => {
                        graph.diagnostics.entry(uri.clone()).or_default().push(
                            resource_diagnostic(
                                &reference,
                                "qvt.invalidModuleResource",
                                format!(
                                    "Could not parse imported resource `{}`: {error}",
                                    reference.raw
                                ),
                            ),
                        );
                        continue;
                    }
                }
                record_resolved_import(
                    &mut graph,
                    &uri,
                    &resource_uri,
                    ResourceKind::Module,
                    &reference,
                );
                pending.push_back(resource_uri);
                continue;
            };

            if *open_uri != resource_uri {
                graph
                    .documents
                    .insert(open_uri.to_owned(), open_document.clone());
                pending.push_back(open_uri.to_owned());
                record_resolved_import(
                    &mut graph,
                    &uri,
                    open_uri,
                    ResourceKind::Module,
                    &reference,
                );
            } else {
                record_resolved_import(
                    &mut graph,
                    &uri,
                    &resource_uri,
                    ResourceKind::Module,
                    &reference,
                );
            }
        }
    }

    fn record_resolved_import(
        graph: &mut ResourceGraph,
        source_uri: &str,
        target_uri: &str,
        kind: ResourceKind,
        reference: &ResourceReference,
    ) {
        let imports = graph.imports.entry(source_uri.to_owned()).or_default();
        if imports.iter().any(|import| {
            import.uri == target_uri
                && import.alias == reference.alias
                && import.imported_names == reference.imported_names
        }) {
            return;
        }
        imports.push(ResolvedResource {
            uri: target_uri.to_owned(),
            kind,
            alias: reference.alias.clone(),
            imported_names: reference.imported_names.clone(),
        });
    }

    for (uri, diagnostics) in &graph.diagnostics {
        if let Some(document) = graph.documents.get_mut(uri) {
            document.diagnostics.extend(diagnostics.iter().cloned());
        }
    }
    graph
}

pub(crate) fn validate_external_model_usage(
    documents: &mut HashMap<String, Document>,
    models: &HashMap<String, ExternalModel>,
    imports: &HashMap<String, Vec<ResolvedResource>>,
) {
    let document_uris = documents.keys().cloned().collect::<Vec<_>>();
    for uri in document_uris {
        let Some(document) = documents.get_mut(&uri) else {
            continue;
        };
        let imported_models = imports
            .get(&uri)
            .into_iter()
            .flatten()
            .filter(|resource| resource.kind == ResourceKind::Model)
            .filter_map(|resource| models.get(&resource.uri))
            .collect::<Vec<_>>();
        if imported_models.is_empty() {
            continue;
        }

        let mut aliases: HashMap<String, Vec<&ExternalModel>> = HashMap::new();
        for resource in imports
            .get(&uri)
            .into_iter()
            .flatten()
            .filter(|resource| resource.kind == ResourceKind::Model)
        {
            let Some(model) = models.get(&resource.uri) else {
                continue;
            };
            for alias in resource
                .alias
                .iter()
                .map(String::as_str)
                .chain(model.package_name.iter().map(String::as_str))
            {
                let entry = aliases.entry(alias.to_owned()).or_default();
                if !entry.iter().any(|existing| existing.uri == model.uri) {
                    entry.push(model);
                }
            }
        }

        let mut variable_types = HashMap::new();
        let mut new_diagnostics = Vec::new();
        for (symbol_index, symbol) in document.symbols.iter().enumerate() {
            if symbol.kind != SymbolKind::Variable {
                continue;
            }
            let Some(type_name) = symbol.type_name.as_deref() else {
                continue;
            };
            if is_builtin_type(type_name) {
                continue;
            }
            let Some((model, classifier_name)) =
                model_and_classifier(type_name, &aliases, &imported_models)
            else {
                continue;
            };
            if let Some(domain_model) = symbol.domain_model.as_deref() {
                let declared_model_type = document
                    .symbols
                    .iter()
                    .find(|candidate| {
                        candidate.kind == SymbolKind::Model && candidate.name == domain_model
                    })
                    .and_then(|candidate| candidate.type_name.as_deref());
                let classifier_model_type = type_name.split("::").next();
                if type_name.contains("::") {
                    if let (Some(declared), Some(actual), Some((start, end))) = (
                        declared_model_type,
                        classifier_model_type,
                        symbol.type_range,
                    ) {
                        if declared != actual {
                            new_diagnostics.push(Diagnostic {
                                start,
                                end,
                                severity: Severity::Error,
                                code: "qvt.domainTypeMismatch",
                                message: format!(
                                    "Domain `{domain_model}` uses metamodel `{declared}`, but `{classifier_name}` belongs to `{actual}`."
                                ),
                            });
                        }
                    }
                }
            }
            let Some(classifier) = model.classifiers.iter().find(|classifier| {
                classifier.name == classifier_name
                    || classifier.qualified_name == classifier_name
                    || classifier
                        .qualified_name
                        .ends_with(&format!("::{classifier_name}"))
            }) else {
                if symbol.domain_model.is_some() || type_name.contains("::") {
                    if let Some((start, end)) = symbol.type_range {
                        new_diagnostics.push(Diagnostic {
                            start,
                            end,
                            severity: Severity::Error,
                            code: "qvt.unknownClassifier",
                            message: format!(
                                "Classifier `{classifier_name}` is not declared in model `{}`.",
                                model.package_name.as_deref().unwrap_or(&model.uri)
                            ),
                        });
                    }
                }
                continue;
            };
            variable_types.insert(symbol_index, (model.uri.as_str(), classifier.name.as_str()));
        }

        for token_index in 0..document.tokens.len() {
            let Some(base_token) = document.tokens.get(token_index) else {
                continue;
            };
            if base_token.kind != TokenKind::Identifier {
                continue;
            }
            let Some(occurrence) = document.occurrence_at(base_token.start) else {
                continue;
            };
            if occurrence.target_uri != uri {
                continue;
            }
            let Some((model_uri, mut classifier_name)) =
                variable_types.get(&occurrence.symbol_index).copied()
            else {
                continue;
            };
            let Some(model) = models.get(model_uri) else {
                continue;
            };
            let mut owner_index = token_index;
            let mut member_index = token_index + 2;
            loop {
                if token_text_at(document, owner_index + 1) != Some(".")
                    || document
                        .tokens
                        .get(member_index)
                        .is_none_or(|member| member.kind != TokenKind::Identifier)
                {
                    break;
                }
                if token_text_at(document, member_index + 1) == Some("(") {
                    break;
                }
                let Some(classifier) = model
                    .classifiers
                    .iter()
                    .find(|candidate| candidate.name == classifier_name)
                else {
                    break;
                };
                let member = &document.tokens[member_index];
                let member_name = token_text(document, member);
                let mut visited = HashSet::new();
                let Some(feature) = find_feature(model, classifier, member_name, &mut visited)
                else {
                    new_diagnostics.push(Diagnostic {
                        start: member.start,
                        end: member.end,
                        severity: Severity::Error,
                        code: "qvt.unknownFeature",
                        message: format!(
                            "Feature `{member_name}` is not declared on classifier `{}`.",
                            classifier.name
                        ),
                    });
                    break;
                };
                let Some(next_type) = feature.type_name.as_deref() else {
                    break;
                };
                let Some(next_classifier) = model
                    .classifiers
                    .iter()
                    .find(|candidate| candidate.name == next_type)
                else {
                    break;
                };
                classifier_name = next_classifier.name.as_str();
                owner_index = member_index;
                member_index += 2;
            }
        }

        document.diagnostics.extend(new_diagnostics);
        document.diagnostics.sort_by(|left, right| {
            (left.start, left.end, left.code, &left.message).cmp(&(
                right.start,
                right.end,
                right.code,
                &right.message,
            ))
        });
        document.diagnostics.dedup_by(|left, right| {
            left.start == right.start
                && left.end == right.end
                && left.code == right.code
                && left.message == right.message
        });
    }
}

fn model_and_classifier<'a>(
    type_name: &'a str,
    aliases: &HashMap<String, Vec<&'a ExternalModel>>,
    imported_models: &[&'a ExternalModel],
) -> Option<(&'a ExternalModel, &'a str)> {
    let parts = type_name.split("::").collect::<Vec<_>>();
    let (alias, classifier_name) = match parts.as_slice() {
        [classifier] => (None, *classifier),
        [alias, .., classifier] => (Some(*alias), *classifier),
        _ => return None,
    };
    if let Some(alias) = alias {
        let candidates = aliases.get(alias)?;
        return (candidates.len() == 1).then(|| (candidates[0], classifier_name));
    }
    if imported_models.len() == 1 {
        Some((imported_models[0], classifier_name))
    } else {
        None
    }
}

fn is_builtin_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "Boolean"
            | "Integer"
            | "Real"
            | "String"
            | "UnlimitedNatural"
            | "OclAny"
            | "OclVoid"
            | "OclInvalid"
            | "OclUndefined"
            | "Collection"
            | "Set"
            | "OrderedSet"
            | "Sequence"
            | "Bag"
            | "List"
            | "Tuple"
            | "Dict"
    )
}

fn find_feature<'a>(
    model: &'a ExternalModel,
    classifier: &'a ExternalClassifier,
    name: &str,
    visited: &mut HashSet<String>,
) -> Option<&'a ExternalFeature> {
    if !visited.insert(classifier.name.clone()) {
        return None;
    }
    classifier
        .features
        .iter()
        .find(|feature| feature.name == name)
        .or_else(|| {
            classifier.super_types.iter().find_map(|super_type| {
                model
                    .classifiers
                    .iter()
                    .find(|candidate| candidate.name == *super_type)
                    .and_then(|candidate| find_feature(model, candidate, name, visited))
            })
        })
}

fn token_text<'a>(document: &'a Document, token: &crate::analysis::Token) -> &'a str {
    document
        .text
        .get(token.start..token.end)
        .unwrap_or_default()
}

fn token_text_at(document: &Document, index: usize) -> Option<&str> {
    document
        .tokens
        .get(index)
        .map(|token| token_text(document, token))
}

fn resolve_resource_path(
    reference: &ResourceReference,
    source_uri: &str,
    dialect: Dialect,
    workspace_roots: &[PathBuf],
    open_documents: &HashMap<String, Document>,
) -> Option<PathBuf> {
    let raw = reference.raw.trim();
    if raw.is_empty() {
        return None;
    }

    let mut candidates = Vec::new();
    if let Ok(url) = Url::parse(raw) {
        if url.scheme() != "file" {
            return None;
        }
        candidates.push(url.to_file_path().ok()?);
    } else {
        let mut relative = PathBuf::from(raw);
        if reference.is_unit {
            relative = PathBuf::from(raw.replace('.', std::path::MAIN_SEPARATOR_STR));
        }
        if relative.is_absolute() {
            candidates.push(relative);
        } else {
            if let Some(source_path) = uri_to_path(source_uri) {
                if let Some(parent) = source_path.parent() {
                    candidates.push(parent.join(&relative));
                }
            }
            candidates.extend(workspace_roots.iter().map(|root| root.join(&relative)));
        }
    }

    let mut expanded = Vec::new();
    for candidate in candidates {
        expanded.push(candidate.clone());
        if candidate.extension().is_none() {
            let extensions: &[&str] = if reference.kind == ResourceKind::Model {
                &["ecore", "xmi", "xml"]
            } else {
                match dialect {
                    Dialect::Operational => &["qvto", "qvtr", "qvtc"],
                    Dialect::Relations => &["qvtr", "qvto", "qvtc"],
                    Dialect::Core => &["qvtc", "qvto", "qvtr"],
                }
            };
            expanded.extend(extensions.iter().map(|extension| {
                let mut path = candidate.clone();
                path.set_extension(extension);
                path
            }));
        }
    }

    expanded.into_iter().find(|candidate| {
        (candidate.is_file() || open_document_for_path(open_documents, candidate).is_some())
            && candidate.is_absolute()
    })
}

fn resolve_namespace_path(namespace_uri: &str, workspace_roots: &[PathBuf]) -> Option<PathBuf> {
    let url = Url::parse(namespace_uri).ok()?;
    if url.scheme() == "file" {
        return None;
    }

    let mut relative_paths = Vec::new();
    if let Some(segments) = url.path_segments() {
        let segments = segments
            .filter(|segment| !segment.is_empty())
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if !segments.is_empty() {
            let mut relative = PathBuf::new();
            for segment in &segments {
                relative.push(segment);
            }
            relative_paths.push(relative.clone());
            if relative.extension().is_none() {
                relative.set_extension("ecore");
                relative_paths.push(relative);
            }
            if let Some(filename) = segments.last() {
                relative_paths.push(filename.with_extension("ecore"));
                relative_paths.push(PathBuf::from("models").join(filename.with_extension("ecore")));
            }
        }
    }
    if let Some(last_segment) = namespace_uri
        .rsplit(['/', ':'])
        .find(|segment| !segment.is_empty())
    {
        let filename = PathBuf::from(last_segment);
        relative_paths.push(filename.with_extension("ecore"));
        relative_paths.push(PathBuf::from("models").join(filename.with_extension("ecore")));
    }

    let mut seen = HashSet::new();
    for root in workspace_roots {
        for relative in &relative_paths {
            let candidate = root.join(relative);
            if !seen.insert(candidate.clone()) || !candidate.is_file() {
                continue;
            }
            let Ok(text) = fs::read_to_string(&candidate) else {
                continue;
            };
            if parse_ecore(&file_uri(&candidate), &text)
                .ok()
                .and_then(|model| model.namespace_uri)
                .as_deref()
                == Some(namespace_uri)
            {
                return Some(candidate);
            }
        }
    }
    None
}

fn open_document_for_path<'a>(
    open_documents: &'a HashMap<String, Document>,
    path: &Path,
) -> Option<(&'a String, &'a Document)> {
    let target = normalized_path(path);
    open_documents.iter().find(|(uri, _)| {
        uri_to_path(uri).is_some_and(|open_path| normalized_path(&open_path) == target)
    })
}

fn normalized_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}

fn file_uri(path: &Path) -> String {
    Url::from_file_path(path)
        .map(String::from)
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn unresolved_resource_diagnostic(reference: &ResourceReference) -> Diagnostic {
    resource_diagnostic(
        reference,
        "qvt.unresolvedResource",
        format!(
            "Could not resolve local resource `{}`. Use a file URI or a path relative to the document or workspace.",
            reference.raw
        ),
    )
}

fn resource_diagnostic(
    reference: &ResourceReference,
    code: &'static str,
    message: String,
) -> Diagnostic {
    Diagnostic {
        start: reference.start,
        end: reference.end,
        severity: Severity::Error,
        code,
        message,
    }
}

pub(crate) fn parse_ecore(uri: &str, text: &str) -> Result<ExternalModel, String> {
    let xml = XmlDocument::parse(text).map_err(|error| error.to_string())?;
    let root = xml.root_element();
    let packages = root
        .descendants()
        .filter(|node| node.tag_name().name() == "EPackage")
        .collect::<Vec<_>>();
    let Some(root_package) = packages.first().copied() else {
        return Err("XML resource does not contain an EPackage".to_owned());
    };

    let mut classifiers = Vec::new();
    for node in root.descendants().filter(|node| {
        matches!(
            node.tag_name().name(),
            "eClassifiers" | "EClass" | "EEnum" | "EDataType"
        )
    }) {
        let type_name =
            local_attribute(node, "type").unwrap_or_else(|| node.tag_name().name().to_owned());
        let kind = match type_name.rsplit(':').next().unwrap_or(&type_name) {
            "EClass" => ExternalClassifierKind::Class,
            "EEnum" => ExternalClassifierKind::Enumeration,
            "EDataType" => ExternalClassifierKind::DataType,
            _ => continue,
        };
        let Some(name) = local_attribute(node, "name") else {
            continue;
        };
        let mut packages = node
            .ancestors()
            .filter(|ancestor| ancestor.tag_name().name() == "EPackage")
            .filter_map(|ancestor| local_attribute(ancestor, "name"))
            .collect::<Vec<_>>();
        packages.reverse();
        let qualified_name = packages
            .iter()
            .chain(std::iter::once(&name))
            .cloned()
            .collect::<Vec<_>>()
            .join("::");
        let super_types = local_attribute(node, "eSuperTypes")
            .map(|value| value.split_whitespace().map(ecore_type_name).collect())
            .unwrap_or_default();
        let features = node
            .children()
            .filter(|child| child.tag_name().name() == "eStructuralFeatures")
            .filter_map(|child| {
                Some(ExternalFeature {
                    name: local_attribute(child, "name")?,
                    type_name: local_attribute(child, "eType").map(|value| ecore_type_name(&value)),
                    is_reference: local_attribute(child, "type")
                        .is_some_and(|value| value.ends_with("EReference")),
                    lower_bound: local_attribute(child, "lowerBound")
                        .and_then(|value| value.parse().ok()),
                    upper_bound: local_attribute(child, "upperBound")
                        .and_then(|value| value.parse().ok()),
                })
            })
            .collect();
        let literals = node
            .children()
            .filter(|child| child.tag_name().name() == "eLiterals")
            .filter_map(|child| local_attribute(child, "name"))
            .collect();
        classifiers.push(ExternalClassifier {
            qualified_name,
            name,
            kind,
            super_types,
            features,
            literals,
        });
    }

    Ok(ExternalModel {
        uri: uri.to_owned(),
        package_name: local_attribute(root_package, "name"),
        namespace_uri: local_attribute(root_package, "nsURI"),
        classifiers,
    })
}

fn local_attribute(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value().to_owned())
}

fn ecore_type_name(value: &str) -> String {
    let value = value.split_whitespace().last().unwrap_or(value);
    let value = value.rsplit("#//").next().unwrap_or(value);
    value
        .trim_start_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(value)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::SystemTime};

    #[test]
    fn parses_ecore_classifiers_and_features() {
        let model = parse_ecore(
            "file:///model.ecore",
            r##"
<ecore:EPackage xmlns:ecore="http://www.eclipse.org/emf/2002/Ecore"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
    name="library" nsURI="urn:library">
  <eClassifiers xsi:type="ecore:EClass" name="Book"
      eSuperTypes="#//NamedElement">
    <eStructuralFeatures xsi:type="ecore:EAttribute" name="title"
        eType="ecore:EDataType http://www.eclipse.org/emf/2002/Ecore#//EString"
        lowerBound="1"/>
    <eStructuralFeatures xsi:type="ecore:EReference" name="author"
        eType="#//Author"/>
  </eClassifiers>
  <eClassifiers xsi:type="ecore:EEnum" name="Genre">
    <eLiterals name="Mystery"/>
  </eClassifiers>
</ecore:EPackage>
"##,
        )
        .expect("valid Ecore model");
        assert_eq!(model.package_name.as_deref(), Some("library"));
        assert_eq!(model.namespace_uri.as_deref(), Some("urn:library"));
        let book = model
            .classifiers
            .iter()
            .find(|classifier| classifier.name == "Book")
            .expect("Book classifier");
        assert_eq!(book.super_types, ["NamedElement"]);
        assert_eq!(book.features[0].type_name.as_deref(), Some("EString"));
        assert_eq!(book.features[1].type_name.as_deref(), Some("Author"));
        assert!(book.features[1].is_reference);
        let genre = model
            .classifiers
            .iter()
            .find(|classifier| classifier.name == "Genre")
            .expect("Genre classifier");
        assert_eq!(genre.kind, ExternalClassifierKind::Enumeration);
        assert_eq!(genre.literals, ["Mystery"]);
    }

    #[test]
    fn resolves_relative_qvt_and_ecore_resources() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qvt-lsp-resource-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("lib")).expect("create test workspace");
        fs::create_dir_all(root.join("models")).expect("create model directory");
        fs::write(
            root.join("lib/base.qvtr"),
            r#"
transformation Base(source : SourceMM, target : TargetMM) {
  relation Shared {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
}
"#,
        )
        .expect("write imported QVT module");
        fs::write(
            root.join("models/library.ecore"),
            r##"<ecore:EPackage xmlns:ecore="http://www.eclipse.org/emf/2002/Ecore" name="library" nsURI="urn:library"><eClassifiers xsi:type="ecore:EClass" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" name="Book"/></ecore:EPackage>"##,
        )
        .expect("write Ecore model");
        let root_uri = Url::from_file_path(root.join("main.qvtr"))
            .expect("test file URI")
            .to_string();
        let source = r#"
import 'lib/base.qvtr';
import 'models/library.ecore';
transformation Main(source : SourceMM, target : TargetMM) {
  relation MainRelation {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
}
"#;
        let document = analyze_document(&root_uri, source).expect("analyze root module");
        let open_documents = HashMap::from([(root_uri.clone(), document)]);

        let graph = resolve_resources(&open_documents, std::slice::from_ref(&root));

        assert!(graph.documents.values().any(|document| {
            document
                .symbols
                .iter()
                .any(|symbol| symbol.name == "Shared")
        }));
        let imports = graph
            .imports
            .get(&root_uri)
            .expect("record resolved module and model imports");
        assert!(imports
            .iter()
            .any(|import| import.kind == ResourceKind::Module));
        assert!(imports
            .iter()
            .any(|import| import.kind == ResourceKind::Model));
        assert_eq!(graph.models.len(), 1);
        assert!(graph.models.values().any(|model| {
            model
                .classifiers
                .iter()
                .any(|classifier| classifier.name == "Book")
        }));
        assert!(!graph
            .diagnostics
            .values()
            .flatten()
            .any(|diagnostic| diagnostic.code.starts_with("qvt.unresolved")));
        fs::remove_dir_all(root).expect("remove test workspace");
    }

    #[test]
    fn resolves_nested_imports_without_looping_on_cycles() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qvt-lsp-import-cycle-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test workspace");
        fs::write(
            root.join("first.qvtr"),
            "import 'second.qvtr';\ntransformation First(source : SourceMM, target : TargetMM) {}",
        )
        .expect("write first module");
        fs::write(
            root.join("second.qvtr"),
            "import 'first.qvtr';\ntransformation Second(source : SourceMM, target : TargetMM) {}",
        )
        .expect("write second module");
        let first_uri = Url::from_file_path(root.join("first.qvtr"))
            .expect("test file URI")
            .to_string();
        let text = fs::read_to_string(root.join("first.qvtr")).expect("read first module");
        let document = analyze_document(&first_uri, &text).expect("analyze first module");
        let graph = resolve_resources(
            &HashMap::from([(first_uri.clone(), document)]),
            std::slice::from_ref(&root),
        );

        assert_eq!(graph.documents.len(), 2);
        assert_eq!(graph.imports.len(), 2);
        assert!(graph.imports.values().all(|imports| imports
            .iter()
            .any(|import| import.kind == ResourceKind::Module)));
        fs::remove_dir_all(root).expect("remove test workspace");
    }

    #[test]
    fn diagnoses_unresolved_external_resources() {
        let uri = "file:///workspace/main.qvtr";
        let source =
            "import 'missing.qvtr';\ntransformation Main(source : SourceMM, target : TargetMM) {}";
        let document = analyze_document(uri, source).expect("analyze module");
        let graph = resolve_resources(&HashMap::from([(uri.to_owned(), document)]), &[]);

        assert!(graph.diagnostics.get(uri).is_some_and(|diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "qvt.unresolvedResource")
        }));
    }

    #[test]
    fn resolves_ecore_by_namespace_uri_inside_the_workspace() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qvt-lsp-namespace-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("models")).expect("create test workspace");
        fs::write(
            root.join("models/source.ecore"),
            r#"<ecore:EPackage xmlns:ecore="http://www.eclipse.org/emf/2002/Ecore" name="source" nsURI="urn:source"><eClassifiers xsi:type="ecore:EClass" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" name="Item"/></ecore:EPackage>"#,
        )
        .expect("write Ecore model");
        let uri = Url::from_file_path(root.join("main.qvto"))
            .expect("test file URI")
            .to_string();
        let document = analyze_document(
            &uri,
            "modeltype SourceMM uses 'urn:source';\ntransformation Main() {}",
        )
        .expect("analyze module");
        let graph = resolve_resources(
            &HashMap::from([(uri.clone(), document)]),
            std::slice::from_ref(&root),
        );

        assert!(graph
            .models
            .values()
            .any(|model| model.namespace_uri.as_deref() == Some("urn:source")));
        assert!(!graph
            .diagnostics
            .get(&uri)
            .is_some_and(|diagnostics| diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "qvt.unresolvedResource")));
        fs::remove_dir_all(root).expect("remove test workspace");
    }

    #[test]
    fn validates_relation_types_and_features_against_imported_ecore() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qvt-lsp-conformance-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("models")).expect("create test workspace");
        let ecore = |package: &str, classifiers: &str| {
            format!(
                r#"<ecore:EPackage xmlns:ecore="http://www.eclipse.org/emf/2002/Ecore" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" name="{package}">{classifiers}</ecore:EPackage>"#
            )
        };
        fs::write(
            root.join("models/source.ecore"),
            ecore(
                "source",
                r##"<eClassifiers xsi:type="ecore:EClass" name="Book"><eStructuralFeatures xsi:type="ecore:EAttribute" name="title" eType="ecore:EDataType http://www.eclipse.org/emf/2002/Ecore#//EString"/><eStructuralFeatures xsi:type="ecore:EReference" name="author" eType="#//Author"/></eClassifiers><eClassifiers xsi:type="ecore:EClass" name="Author"><eStructuralFeatures xsi:type="ecore:EAttribute" name="name" eType="ecore:EDataType http://www.eclipse.org/emf/2002/Ecore#//EString"/></eClassifiers>"##,
            ),
        )
        .expect("write source metamodel");
        fs::write(
            root.join("models/target.ecore"),
            ecore(
                "target",
                r#"<eClassifiers xsi:type="ecore:EClass" name="Book"/>"#,
            ),
        )
        .expect("write target metamodel");

        let uri = Url::from_file_path(root.join("main.qvtr"))
            .expect("test file URI")
            .to_string();
        let source = r#"
import SourceMM: 'models/source.ecore';
import TargetMM: 'models/target.ecore';
transformation Demo(source : SourceMM, target : SourceMM) {
  relation Convert {
    checkonly domain source s : SourceMM::Book {};
    enforce domain target t : TargetMM::Book {};
    primitive domain bad : SourceMM::Missing;
    where { s.author.name = t.unknown; }
  }
}
"#;
        let document = analyze_document(&uri, source).expect("analyze QVT module");
        let mut graph = resolve_resources(
            &HashMap::from([(uri.clone(), document)]),
            std::slice::from_ref(&root),
        );
        crate::analysis::resolve_imported_references(&mut graph.documents, &graph.imports);
        validate_external_model_usage(&mut graph.documents, &graph.models, &graph.imports);

        let codes = graph.documents[&uri]
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code)
            .collect::<Vec<_>>();
        assert!(
            !codes.contains(&"qvt.syntax"),
            "{:#?}",
            graph.documents[&uri].diagnostics
        );
        assert!(
            !codes.contains(&"qvt.invalidModelResource"),
            "{:#?}",
            graph.documents[&uri].diagnostics
        );
        assert!(
            codes.contains(&"qvt.unknownClassifier"),
            "{:#?}",
            graph.documents[&uri].diagnostics
        );
        assert!(
            codes.contains(&"qvt.domainTypeMismatch"),
            "{:#?}",
            graph.documents[&uri].diagnostics
        );
        assert!(
            codes.contains(&"qvt.unknownFeature"),
            "{:#?}",
            graph.documents[&uri].diagnostics
        );
        fs::remove_dir_all(root).expect("remove test workspace");
    }

    #[test]
    fn validates_operational_mapping_parameter_features() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qvt-lsp-operational-type-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("models")).expect("create test workspace");
        fs::write(
            root.join("models/source.ecore"),
            r#"<ecore:EPackage xmlns:ecore="http://www.eclipse.org/emf/2002/Ecore" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" name="source"><eClassifiers xsi:type="ecore:EClass" name="Book"><eStructuralFeatures xsi:type="ecore:EAttribute" name="title" eType="ecore:EDataType http://www.eclipse.org/emf/2002/Ecore#//EString"/></eClassifiers></ecore:EPackage>"#,
        )
        .expect("write Ecore model");
        let uri = Url::from_file_path(root.join("main.qvto"))
            .expect("test file URI")
            .to_string();
        let source = r#"
modeltype SourceMM uses 'models/source.ecore';
transformation Demo() {
  mapping Read(in item : SourceMM::Book) {
    init { item.missing; }
  }
}
"#;
        let document = analyze_document(&uri, source).expect("analyze QVT module");
        let mut graph = resolve_resources(
            &HashMap::from([(uri.clone(), document)]),
            std::slice::from_ref(&root),
        );
        crate::analysis::resolve_imported_references(&mut graph.documents, &graph.imports);
        validate_external_model_usage(&mut graph.documents, &graph.models, &graph.imports);

        assert!(graph.documents[&uri]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.unknownFeature"));
        assert!(!graph.documents[&uri]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.syntax"));
        fs::remove_dir_all(root).expect("remove test workspace");
    }
}
