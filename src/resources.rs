use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};

use roxmltree::{Document as XmlDocument, Node};
use url::Url;

use crate::{
    analysis::{analyze_document, Diagnostic, Document, ResourceKind, ResourceReference, Severity},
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
            ) else {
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
                if graph.models.contains_key(&resource_uri) {
                    continue;
                }
                match fs::read_to_string(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|text| parse_ecore(&resource_uri, &text))
                {
                    Ok(model) => {
                        graph.models.insert(resource_uri, model);
                    }
                    Err(error) => {
                        graph
                            .diagnostics
                            .entry(uri.clone())
                            .or_default()
                            .push(resource_diagnostic(
                                &reference,
                                "qvt.invalidModelResource",
                                format!(
                                    "Could not load model resource `{}`: {error}",
                                    reference.raw
                                ),
                            ))
                    }
                }
                continue;
            }

            if graph.documents.contains_key(&resource_uri) {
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
                pending.push_back(resource_uri);
                continue;
            };

            if *open_uri != resource_uri {
                graph
                    .documents
                    .insert(open_uri.to_owned(), open_document.clone());
                pending.push_back(open_uri.to_owned());
            }
        }
    }

    for (uri, diagnostics) in &graph.diagnostics {
        if let Some(document) = graph.documents.get_mut(uri) {
            document.diagnostics.extend(diagnostics.iter().cloned());
        }
    }
    graph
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
}
