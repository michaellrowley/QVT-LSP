use std::{
    collections::{HashMap, HashSet},
    error::Error,
    path::PathBuf,
};

use lsp_server::{Connection, Message, Notification, Response};
use serde_json::{json, Value};
use url::Url;

use crate::analysis::{
    analyze_document, resolve_imported_references, Document, Occurrence, ResolvedResource,
    ResourceKind, Severity, Symbol, SymbolKind, Token,
};
use crate::resources::{
    resolve_resources, validate_external_model_usage, ExternalClassifierKind, ExternalModel,
};

type Documents = HashMap<String, Document>;
type DocumentVersions = HashMap<String, i64>;

#[derive(Default)]
struct Workspace {
    documents: Documents,
    open_documents: Documents,
    versions: DocumentVersions,
    roots: Vec<PathBuf>,
    models: HashMap<String, ExternalModel>,
    imports: HashMap<String, Vec<ResolvedResource>>,
}

impl Workspace {
    fn new(initialize_params: &Value) -> Self {
        let mut roots = Vec::new();
        if let Some(uri) = initialize_params.get("rootUri").and_then(Value::as_str) {
            add_workspace_root(&mut roots, uri);
        }
        if let Some(folders) = initialize_params
            .get("workspaceFolders")
            .and_then(Value::as_array)
        {
            for uri in folders
                .iter()
                .filter_map(|folder| folder.get("uri").and_then(Value::as_str))
            {
                add_workspace_root(&mut roots, uri);
            }
        }
        if roots.is_empty() {
            if let Some(path) = initialize_params
                .get("rootPath")
                .and_then(Value::as_str)
                .map(PathBuf::from)
            {
                roots.push(path);
            }
        }
        Self {
            roots,
            ..Self::default()
        }
    }

    fn rebuild_resources(&mut self) {
        let mut graph = resolve_resources(&self.open_documents, &self.roots);
        resolve_imported_references(&mut graph.documents, &graph.imports);
        validate_external_model_usage(&mut graph.documents, &graph.models, &graph.imports);
        self.documents = graph.documents;
        self.models = graph.models;
        self.imports = graph.imports;
    }
}

fn add_workspace_root(roots: &mut Vec<PathBuf>, uri: &str) {
    let Some(path) = Url::parse(uri).ok().and_then(|url| url.to_file_path().ok()) else {
        return;
    };
    if !roots.contains(&path) {
        roots.push(path);
    }
}

#[derive(Debug)]
struct RpcError {
    code: i32,
    message: String,
}

impl RpcError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }

    fn request_failed(message: impl Into<String>) -> Self {
        Self {
            code: -32803,
            message: message.into(),
        }
    }

    fn method_not_found(method: &str) -> Self {
        Self {
            code: -32601,
            message: format!("Method not found: {method}"),
        }
    }
}

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    let (connection, io_threads) = Connection::stdio();
    let initialize_params = connection.initialize(server_capabilities())?;
    let mut workspace = Workspace::new(&initialize_params);
    let mut shutdown_requested = false;
    let mut exit_received = false;

    while let Ok(message) = connection.receiver.recv() {
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    shutdown_requested = true;
                    continue;
                }
                let response = if shutdown_requested {
                    Response::new_err(request.id, -32803, "Server is shutting down".to_owned())
                } else {
                    match handle_request(
                        &request.method,
                        &request.params,
                        &workspace.documents,
                        &workspace.models,
                        &workspace.imports,
                    ) {
                        Ok(result) => Response::new_ok(request.id, result),
                        Err(error) => Response::new_err(request.id, error.code, error.message),
                    }
                };
                connection.sender.send(Message::Response(response))?;
            }
            Message::Notification(notification) => {
                if notification.method == "exit" {
                    exit_received = true;
                    break;
                }
                if !shutdown_requested {
                    handle_notification(&connection, &mut workspace, &notification)?;
                }
            }
            Message::Response(_) => {}
        }
    }

    drop(connection);
    if exit_received {
        drop(io_threads);
        if !shutdown_requested {
            return Err(std::io::Error::other("received exit before shutdown").into());
        }
    } else {
        io_threads.join()?;
    }
    Ok(())
}

fn server_capabilities() -> Value {
    json!({
        "textDocumentSync": {
            "openClose": true,
            "change": 1
        },
        "completionProvider": {
            "resolveProvider": false,
            "triggerCharacters": [".", ":"]
        },
        "hoverProvider": true,
        "definitionProvider": true,
        "referencesProvider": true,
        "renameProvider": {
            "prepareProvider": true
        },
        "documentSymbolProvider": true,
        "workspaceSymbolProvider": true,
        "documentFormattingProvider": true
    })
}

fn handle_notification(
    connection: &Connection,
    workspace: &mut Workspace,
    notification: &Notification,
) -> Result<(), Box<dyn Error>> {
    match notification.method.as_str() {
        "textDocument/didOpen" => {
            let Some(text_document) = notification.params.get("textDocument") else {
                eprintln!("qvt-lsp: didOpen notification has no textDocument");
                return Ok(());
            };
            let (Some(uri), Some(text)) = (
                text_document.get("uri").and_then(Value::as_str),
                text_document.get("text").and_then(Value::as_str),
            ) else {
                eprintln!("qvt-lsp: didOpen notification has an invalid textDocument");
                return Ok(());
            };
            let version = text_document.get("version").and_then(Value::as_i64);
            analyze_and_publish(connection, workspace, uri, text, version)?;
        }
        "textDocument/didChange" => {
            let Some(text_document) = notification.params.get("textDocument") else {
                eprintln!("qvt-lsp: didChange notification has no textDocument");
                return Ok(());
            };
            let Some(uri) = text_document.get("uri").and_then(Value::as_str) else {
                eprintln!("qvt-lsp: didChange notification has no document URI");
                return Ok(());
            };
            let version = text_document.get("version").and_then(Value::as_i64);
            if workspace
                .versions
                .get(uri)
                .zip(version.as_ref())
                .is_some_and(|(current, incoming)| incoming <= current)
            {
                return Ok(());
            }
            let Some(text) = notification
                .params
                .get("contentChanges")
                .and_then(Value::as_array)
                .and_then(|changes| changes.first())
                .and_then(|change| change.get("text"))
                .and_then(Value::as_str)
            else {
                eprintln!("qvt-lsp: didChange has no full-document content change for {uri}");
                return Ok(());
            };
            analyze_and_publish(connection, workspace, uri, text, version)?;
        }
        "textDocument/didClose" => {
            let Some(uri) = notification
                .params
                .get("textDocument")
                .and_then(|document| document.get("uri"))
                .and_then(Value::as_str)
            else {
                eprintln!("qvt-lsp: didClose notification has no document URI");
                return Ok(());
            };
            workspace.open_documents.remove(uri);
            workspace.versions.remove(uri);
            workspace.rebuild_resources();
            publish_diagnostics(connection, uri, None, Vec::new())?;
            publish_open_documents(connection, workspace)?;
        }
        _ => {}
    }
    Ok(())
}

fn analyze_and_publish(
    connection: &Connection,
    workspace: &mut Workspace,
    uri: &str,
    text: &str,
    version: Option<i64>,
) -> Result<(), Box<dyn Error>> {
    match analyze_document(uri, text) {
        Ok(document) => {
            workspace.open_documents.insert(uri.to_owned(), document);
            if let Some(version) = version {
                workspace.versions.insert(uri.to_owned(), version);
            } else {
                workspace.versions.remove(uri);
            }
            workspace.rebuild_resources();
            publish_open_documents(connection, workspace)?;
        }
        Err(error) => {
            eprintln!("qvt-lsp: failed to analyze {uri}: {error}");
            workspace.open_documents.remove(uri);
            workspace.versions.remove(uri);
            workspace.rebuild_resources();
            publish_diagnostics(
                connection,
                uri,
                version,
                vec![json!({
                    "range": {
                        "start": {"line": 0, "character": 0},
                        "end": {"line": 0, "character": 0}
                    },
                    "severity": 1,
                    "code": "qvt.analysis",
                    "source": "qvt-lsp",
                    "message": error
                })],
            )?;
            publish_open_documents(connection, workspace)?;
        }
    }
    Ok(())
}

fn publish_open_documents(
    connection: &Connection,
    workspace: &Workspace,
) -> Result<(), Box<dyn Error>> {
    for uri in workspace.open_documents.keys() {
        let Some(document) = workspace.documents.get(uri) else {
            continue;
        };
        let diagnostics = document
            .diagnostics
            .iter()
            .map(|diagnostic| {
                let (start_line, start_character) = document.position_at_offset(diagnostic.start);
                let (end_line, end_character) = document.position_at_offset(diagnostic.end);
                json!({
                    "range": {
                        "start": {"line": start_line, "character": start_character},
                        "end": {"line": end_line, "character": end_character}
                    },
                    "severity": match diagnostic.severity {
                        Severity::Error => 1
                    },
                    "code": diagnostic.code,
                    "source": "qvt-lsp",
                    "message": diagnostic.message
                })
            })
            .collect();
        publish_diagnostics(
            connection,
            uri,
            workspace.versions.get(uri).copied(),
            diagnostics,
        )?;
    }
    Ok(())
}

fn publish_diagnostics(
    connection: &Connection,
    uri: &str,
    version: Option<i64>,
    diagnostics: Vec<Value>,
) -> Result<(), Box<dyn Error>> {
    let mut params = json!({
        "uri": uri,
        "diagnostics": diagnostics
    });
    if let Some(version) = version {
        params["version"] = json!(version);
    }
    connection.sender.send(Message::Notification(Notification {
        method: "textDocument/publishDiagnostics".to_owned(),
        params,
    }))?;
    Ok(())
}

fn handle_request(
    method: &str,
    params: &Value,
    documents: &Documents,
    models: &HashMap<String, ExternalModel>,
    imports: &HashMap<String, Vec<ResolvedResource>>,
) -> Result<Value, RpcError> {
    match method {
        "textDocument/completion" => completion(params, documents, models, imports),
        "textDocument/hover" => hover(params, documents, models, imports),
        "textDocument/definition" => definition(params, documents),
        "textDocument/references" => references(params, documents),
        "textDocument/prepareRename" => prepare_rename(params, documents),
        "textDocument/rename" => rename(params, documents),
        "textDocument/documentSymbol" => document_symbols(params, documents),
        "workspace/symbol" => workspace_symbols(params, documents),
        "textDocument/formatting" => formatting(params, documents),
        _ => Err(RpcError::method_not_found(method)),
    }
}

fn completion(
    params: &Value,
    documents: &Documents,
    models: &HashMap<String, ExternalModel>,
    imports: &HashMap<String, Vec<ResolvedResource>>,
) -> Result<Value, RpcError> {
    let Some((uri, line, character)) = text_location(params) else {
        return Err(RpcError::invalid_params(
            "completion requires textDocument.uri and position",
        ));
    };
    let Some(document) = documents.get(&uri) else {
        return Ok(json!({"isIncomplete": false, "items": []}));
    };
    let offset = document.offset_at_position(line, character);
    let (replace_start, replace_end, prefix) = completion_prefix(document, offset);
    let mut items = Vec::new();
    let mut labels = HashSet::new();
    for keyword in document.dialect.keywords() {
        if keyword.starts_with(&prefix) && labels.insert((*keyword).to_owned()) {
            items.push(json!({
                "label": keyword,
                "kind": 14,
                "detail": format!("{} keyword", document.dialect.name()),
                "textEdit": {
                    "range": range_value(document, replace_start, replace_end),
                    "newText": keyword
                }
            }));
        }
    }
    for symbol in &document.symbols {
        if symbol.name.starts_with(&prefix) && labels.insert(symbol.name.clone()) {
            items.push(json!({
                "label": symbol.name,
                "kind": completion_kind(symbol.kind),
                "detail": format!("{} {}", document.dialect.name(), symbol.kind.label()),
                "textEdit": {
                    "range": range_value(document, replace_start, replace_end),
                    "newText": symbol.name
                }
            }));
        }
    }
    for resource in imports
        .get(&uri)
        .into_iter()
        .flatten()
        .filter(|resource| resource.kind == ResourceKind::Module)
    {
        let Some(imported) = documents.get(&resource.uri) else {
            continue;
        };
        for symbol in &imported.symbols {
            if symbol.name.starts_with(&prefix)
                && resource.imported_names.as_ref().is_none_or(|names| {
                    names
                        .iter()
                        .any(|imported_name| imported_name == &symbol.name)
                })
                && labels.insert(symbol.name.clone())
            {
                items.push(json!({
                    "label": symbol.name,
                    "kind": completion_kind(symbol.kind),
                    "detail": format!("{} {} from {}", imported.dialect.name(), symbol.kind.label(), imported.uri),
                    "textEdit": {
                        "range": range_value(document, replace_start, replace_end),
                        "newText": symbol.name
                    }
                }));
            }
        }
    }
    for model in imports
        .get(&uri)
        .into_iter()
        .flatten()
        .filter(|resource| resource.kind == ResourceKind::Model)
        .filter_map(|resource| models.get(&resource.uri))
    {
        for classifier in &model.classifiers {
            if classifier.name.starts_with(&prefix) && labels.insert(classifier.name.clone()) {
                let kind = match classifier.kind {
                    ExternalClassifierKind::Class => 7,
                    ExternalClassifierKind::Enumeration => 13,
                    ExternalClassifierKind::DataType => 25,
                };
                let namespace = model
                    .namespace_uri
                    .as_deref()
                    .map(|namespace| format!(" (nsURI `{namespace}`)"))
                    .unwrap_or_default();
                items.push(json!({
                    "label": classifier.name,
                    "kind": kind,
                    "detail": format!(
                        "{} from {} in {}{}",
                        classifier.qualified_name,
                        model.package_name.as_deref().unwrap_or("Ecore model"),
                        model.uri,
                        namespace
                    ),
                    "textEdit": {
                        "range": range_value(document, replace_start, replace_end),
                        "newText": classifier.name
                    }
                }));
            }
        }
    }
    items.sort_by(|left, right| {
        left.get("label")
            .and_then(Value::as_str)
            .cmp(&right.get("label").and_then(Value::as_str))
    });
    Ok(json!({"isIncomplete": false, "items": items}))
}

fn completion_prefix(document: &Document, offset: usize) -> (usize, usize, String) {
    if let Some((_, token)) = document.token_at(offset) {
        if token.kind == crate::analysis::TokenKind::Identifier {
            let prefix_end = offset.min(token.end);
            return (
                token.start,
                token.end,
                document
                    .text
                    .get(token.start..prefix_end)
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
    }

    let source = &document.text;
    let mut start = offset.min(source.len());
    while start > 0 && is_identifier_continue(source.as_bytes()[start - 1]) {
        start -= 1;
    }
    (
        start,
        offset.min(source.len()),
        source
            .get(start..offset.min(source.len()))
            .unwrap_or_default()
            .to_owned(),
    )
}

fn hover(
    params: &Value,
    documents: &Documents,
    models: &HashMap<String, ExternalModel>,
    imports: &HashMap<String, Vec<ResolvedResource>>,
) -> Result<Value, RpcError> {
    let Some((uri, line, character)) = text_location(params) else {
        return Err(RpcError::invalid_params(
            "hover requires textDocument.uri and position",
        ));
    };
    let Some(document) = documents.get(&uri) else {
        return Ok(Value::Null);
    };
    let offset = document.offset_at_position(line, character);
    if let Some((target_document, occurrence, symbol)) = resolved_symbol_at(documents, &uri, offset)
    {
        return Ok(json!({
            "contents": {
                "kind": "markdown",
                "value": format!(
                    "**{}** `{}`\n\nDeclared in {}.",
                    symbol.kind.label(),
                    symbol.name,
                    target_document.dialect.name()
                )
            },
            "range": range_value(document, occurrence.start, occurrence.end)
        }));
    }
    let Some((_, token)) = document.token_at(offset) else {
        return Ok(Value::Null);
    };
    let name = document
        .text
        .get(token.start..token.end)
        .unwrap_or_default();
    if token.kind == crate::analysis::TokenKind::Identifier
        && document.dialect.keywords().contains(&name)
    {
        return Ok(json!({
            "contents": {
                "kind": "markdown",
                "value": format!("**{}** — QVT-{} keyword.", name, document.dialect.name().trim_start_matches("QVT-"))
            },
            "range": range_value(document, token.start, token.end)
        }));
    }
    if token.kind == crate::analysis::TokenKind::Identifier {
        if let Some((model, classifier)) = imports
            .get(&uri)
            .into_iter()
            .flatten()
            .filter(|resource| resource.kind == ResourceKind::Model)
            .filter_map(|resource| models.get(&resource.uri))
            .find_map(|model| {
                model
                    .classifiers
                    .iter()
                    .find(|classifier| classifier.name == name)
                    .map(|classifier| (model, classifier))
            })
        {
            let mut description = format!(
                "**{:?}** `{}`\n\nModel: `{}` (`{}`)",
                classifier.kind,
                classifier.qualified_name,
                model.package_name.as_deref().unwrap_or("unknown package"),
                model.uri
            );
            if let Some(namespace_uri) = model.namespace_uri.as_deref() {
                description.push_str(&format!("\n\nnsURI: `{namespace_uri}`"));
            }
            if !classifier.super_types.is_empty() {
                description.push_str(&format!(
                    "\n\nSupertypes: {}",
                    classifier
                        .super_types
                        .iter()
                        .map(|name| format!("`{name}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !classifier.features.is_empty() {
                description.push_str("\n\nFeatures:");
                for feature in &classifier.features {
                    let type_name = feature.type_name.as_deref().unwrap_or("unknown");
                    let reference = if feature.is_reference {
                        " reference"
                    } else {
                        ""
                    };
                    let multiplicity = match (feature.lower_bound, feature.upper_bound) {
                        (Some(lower), Some(upper)) => format!(" [{lower}..{upper}]"),
                        (Some(lower), None) => format!(" [{lower}..*]"),
                        _ => String::new(),
                    };
                    description.push_str(&format!(
                        "\n- `{}`: `{}`{}{}",
                        feature.name, type_name, reference, multiplicity
                    ));
                }
            }
            if !classifier.literals.is_empty() {
                description.push_str(&format!(
                    "\n\nLiterals: {}",
                    classifier
                        .literals
                        .iter()
                        .map(|literal| format!("`{literal}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            return Ok(json!({
                "contents": {
                    "kind": "markdown",
                    "value": description
                },
                "range": range_value(document, token.start, token.end)
            }));
        }
    }
    Ok(Value::Null)
}

fn resolved_symbol_at<'a>(
    documents: &'a Documents,
    uri: &str,
    offset: usize,
) -> Option<(&'a Document, &'a Occurrence, &'a Symbol)> {
    let source_document = documents.get(uri)?;
    let occurrence = source_document.occurrence_at(offset)?;
    let target_document = documents.get(&occurrence.target_uri)?;
    let symbol = target_document.symbols.get(occurrence.symbol_index)?;
    Some((target_document, occurrence, symbol))
}

fn definition(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let Some((uri, line, character)) = text_location(params) else {
        return Err(RpcError::invalid_params(
            "definition requires textDocument.uri and position",
        ));
    };
    let Some(source_document) = documents.get(&uri) else {
        return Ok(Value::Null);
    };
    let offset = source_document.offset_at_position(line, character);
    let Some((target_document, _, symbol)) = resolved_symbol_at(documents, &uri, offset) else {
        return Ok(Value::Null);
    };
    Ok(location_value(target_document, symbol.start, symbol.end))
}

fn references(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let Some((uri, line, character)) = text_location(params) else {
        return Err(RpcError::invalid_params(
            "references requires textDocument.uri and position",
        ));
    };
    let Some(source_document) = documents.get(&uri) else {
        return Ok(json!([]));
    };
    let offset = source_document.offset_at_position(line, character);
    let Some((target_document, occurrence, symbol)) = resolved_symbol_at(documents, &uri, offset)
    else {
        return Ok(json!([]));
    };
    let target_uri = target_document.uri.as_str();
    let symbol_index = occurrence.symbol_index;
    let symbol_start = symbol.start;
    let symbol_end = symbol.end;
    let include_declaration = params
        .get("context")
        .and_then(|context| context.get("includeDeclaration"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let locations = documents
        .values()
        .flat_map(|document| {
            document
                .occurrences
                .iter()
                .filter(move |occurrence| {
                    occurrence.target_uri == target_uri
                        && occurrence.symbol_index == symbol_index
                        && (include_declaration
                            || document.uri != target_uri
                            || occurrence.start != symbol_start
                            || occurrence.end != symbol_end)
                })
                .map(move |occurrence| location_value(document, occurrence.start, occurrence.end))
        })
        .collect::<Vec<_>>();
    Ok(json!(locations))
}

fn prepare_rename(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let Some((uri, line, character)) = text_location(params) else {
        return Err(RpcError::invalid_params(
            "prepareRename requires textDocument.uri and position",
        ));
    };
    let Some(source_document) = documents.get(&uri) else {
        return Ok(Value::Null);
    };
    let offset = source_document.offset_at_position(line, character);
    let Some((target_document, _, symbol)) = resolved_symbol_at(documents, &uri, offset) else {
        return Ok(Value::Null);
    };
    Ok(json!({
        "range": range_value(target_document, symbol.start, symbol.end),
        "placeholder": symbol.name
    }))
}

fn rename(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let Some((uri, line, character)) = text_location(params) else {
        return Err(RpcError::invalid_params(
            "rename requires textDocument.uri and position",
        ));
    };
    let Some(new_name) = params.get("newName").and_then(Value::as_str) else {
        return Err(RpcError::invalid_params("rename requires newName"));
    };
    if !valid_identifier(new_name) {
        return Err(RpcError::invalid_params(format!(
            "`{new_name}` is not a valid QVT identifier"
        )));
    }
    let Some(source_document) = documents.get(&uri) else {
        return Err(RpcError::request_failed("document is not open"));
    };
    let offset = source_document.offset_at_position(line, character);
    let Some((target_document, occurrence, symbol)) = resolved_symbol_at(documents, &uri, offset)
    else {
        return Err(RpcError::request_failed(
            "no declared QVT symbol at the requested position",
        ));
    };
    let target_uri = target_document.uri.clone();
    let target_symbol_index = occurrence.symbol_index;
    if target_document.dialect.keywords().contains(&new_name) {
        return Err(RpcError::invalid_params(format!(
            "`{new_name}` is a reserved {} keyword",
            target_document.dialect.name()
        )));
    }
    if target_document
        .symbols
        .iter()
        .enumerate()
        .any(|(index, other)| {
            index != target_symbol_index
                && other.kind == symbol.kind
                && other.scope == symbol.scope
                && other.name == new_name
        })
    {
        return Err(RpcError::request_failed(format!(
            "renaming `{}` to `{new_name}` would collide with another {}",
            symbol.name,
            symbol.kind.label()
        )));
    }
    let mut edits_by_uri: HashMap<String, Vec<Value>> = HashMap::new();
    for document in documents.values() {
        for occurrence in document.occurrences.iter().filter(|occurrence| {
            occurrence.target_uri == target_uri && occurrence.symbol_index == target_symbol_index
        }) {
            edits_by_uri
                .entry(document.uri.clone())
                .or_default()
                .push(json!({
                    "range": range_value(document, occurrence.start, occurrence.end),
                    "newText": new_name
                }));
        }
    }
    let changes = edits_by_uri
        .into_iter()
        .map(|(uri, edits)| (uri, json!(edits)))
        .collect::<serde_json::Map<_, _>>();
    Ok(json!({"changes": changes}))
}

fn valid_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn document_symbols(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Err(RpcError::invalid_params(
            "documentSymbol requires textDocument.uri",
        ));
    };
    let Some(document) = documents.get(uri) else {
        return Ok(json!([]));
    };
    let items = document
        .symbols
        .iter()
        .map(|symbol| symbol_information(document, symbol))
        .collect::<Vec<_>>();
    Ok(json!(items))
}

fn workspace_symbols(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let items = documents
        .values()
        .flat_map(|document| {
            document
                .symbols
                .iter()
                .filter(|symbol| symbol.name.to_lowercase().contains(&query))
                .map(|symbol| symbol_information(document, symbol))
        })
        .collect::<Vec<_>>();
    Ok(json!(items))
}

fn symbol_information(document: &Document, symbol: &Symbol) -> Value {
    json!({
        "name": symbol.name,
        "kind": lsp_symbol_kind(symbol.kind),
        "location": location_value(document, symbol.start, symbol.end)
    })
}

fn lsp_symbol_kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Transformation
        | SymbolKind::Library
        | SymbolKind::ModelType
        | SymbolKind::Metamodel => 2,
        SymbolKind::Class => 5,
        SymbolKind::Enumeration => 10,
        SymbolKind::Typedef => 26,
        SymbolKind::Mapping
        | SymbolKind::Relation
        | SymbolKind::Helper
        | SymbolKind::Query
        | SymbolKind::Constructor => 12,
        SymbolKind::Model | SymbolKind::Variable => 13,
    }
}

fn completion_kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Transformation
        | SymbolKind::Library
        | SymbolKind::ModelType
        | SymbolKind::Metamodel => 9,
        SymbolKind::Class => 7,
        SymbolKind::Enumeration => 13,
        SymbolKind::Typedef => 25,
        SymbolKind::Mapping
        | SymbolKind::Relation
        | SymbolKind::Helper
        | SymbolKind::Query
        | SymbolKind::Constructor => 3,
        SymbolKind::Model | SymbolKind::Variable => 6,
    }
}

fn formatting(params: &Value, documents: &Documents) -> Result<Value, RpcError> {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Err(RpcError::invalid_params(
            "formatting requires textDocument.uri",
        ));
    };
    let Some(document) = documents.get(uri) else {
        return Ok(json!([]));
    };
    let options = params.get("options").unwrap_or(&Value::Null);
    let insert_spaces = options
        .get("insertSpaces")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let tab_size = options
        .get("tabSize")
        .and_then(Value::as_u64)
        .map(|value| value.clamp(1, 8) as usize)
        .unwrap_or(2);
    let formatted = format_document(document, insert_spaces, tab_size);
    if formatted == document.text {
        return Ok(json!([]));
    }
    let (end_line, end_character) = document.position_at_offset(document.text.len());
    Ok(json!([{
        "range": {
            "start": {"line": 0, "character": 0},
            "end": {"line": end_line, "character": end_character}
        },
        "newText": formatted
    }]))
}

fn format_document(document: &Document, insert_spaces: bool, tab_size: usize) -> String {
    let indent_unit = if insert_spaces {
        " ".repeat(tab_size)
    } else {
        "\t".to_owned()
    };
    let mut formatted = String::with_capacity(document.text.len());
    let mut depth = 0usize;
    let mut line_start = 0usize;

    for line in document.text.split_inclusive('\n') {
        let line_ending = if line.ends_with("\r\n") {
            "\r\n"
        } else if line.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let content_end = line.len() - line_ending.len();
        let content = &line[..content_end];
        let line_end = line_start + content_end;
        let line_tokens = document
            .tokens
            .iter()
            .filter(|token| token.start >= line_start && token.end <= line_end)
            .collect::<Vec<_>>();

        let trimmed = content.trim_matches(|character| matches!(character, ' ' | '\t' | '\r'));
        if !trimmed.is_empty() {
            let leading_closes = line_tokens
                .iter()
                .take_while(|token| token_text(document, token) == "}")
                .count();
            let indent = depth.saturating_sub(leading_closes);
            for _ in 0..indent {
                formatted.push_str(&indent_unit);
            }
            formatted.push_str(trimmed);
        }
        formatted.push_str(line_ending);

        for token in line_tokens {
            match token_text(document, token) {
                "{" => depth += 1,
                "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        line_start += line.len();
    }
    formatted
}

fn token_text<'a>(document: &'a Document, token: &Token) -> &'a str {
    document
        .text
        .get(token.start..token.end)
        .unwrap_or_default()
}

fn text_location(params: &Value) -> Option<(String, u32, u32)> {
    let uri = params.get("textDocument")?.get("uri")?.as_str()?.to_owned();
    let position = params.get("position")?;
    let line = position.get("line")?.as_u64()?.try_into().ok()?;
    let character = position.get("character")?.as_u64()?.try_into().ok()?;
    Some((uri, line, character))
}

fn range_value(document: &Document, start: usize, end: usize) -> Value {
    let (start_line, start_character) = document.position_at_offset(start);
    let (end_line, end_character) = document.position_at_offset(end);
    json!({
        "start": {"line": start_line, "character": start_character},
        "end": {"line": end_line, "character": end_character}
    })
}

fn location_value(document: &Document, start: usize, end: usize) -> Value {
    json!({
        "uri": document.uri,
        "range": range_value(document, start, end)
    })
}

fn is_identifier_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::position_at_offset;

    fn document(uri: &str, text: &str) -> Document {
        analyze_document(uri, text).expect("initialize parser")
    }

    #[test]
    fn initialize_capabilities_use_lsp_server_payload_shape() {
        let capabilities = server_capabilities();
        assert!(capabilities.get("capabilities").is_none());
        assert!(capabilities.get("textDocumentSync").is_some());
    }

    #[test]
    fn completion_includes_dialect_keywords() {
        let uri = "file:///demo.qvto";
        let mut documents = Documents::new();
        documents.insert(
            uri.to_owned(),
            document(uri, "transformation Demo() { mapping Convert() {} }"),
        );
        let result = completion(
            &json!({
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 0}
            }),
            &documents,
            &HashMap::new(),
            &HashMap::new(),
        )
        .expect("completion result");
        assert!(result["items"]
            .as_array()
            .expect("completion items")
            .iter()
            .any(|item| item["label"] == "transformation"));
    }

    #[test]
    fn completion_replaces_the_identifier_under_the_cursor() {
        let uri = "file:///demo.qvto";
        let source = "transformation Demo() { mapping Convert() {} }";
        let mut documents = Documents::new();
        documents.insert(uri.to_owned(), document(uri, source));
        let start = source.find("mapping").expect("mapping keyword");
        let (line, character) = position_at_offset(source, start + 4);
        let result = completion(
            &json!({
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }),
            &documents,
            &HashMap::new(),
            &HashMap::new(),
        )
        .expect("completion result");
        let mapping = result["items"]
            .as_array()
            .expect("completion items")
            .iter()
            .find(|item| item["label"] == "mapping")
            .expect("mapping completion");

        assert_eq!(mapping["textEdit"]["newText"], "mapping");
        assert_eq!(
            mapping["textEdit"]["range"]["start"]["character"],
            json!(start as u64)
        );
        assert_eq!(
            mapping["textEdit"]["range"]["end"]["character"],
            json!((start + "mapping".len()) as u64)
        );
    }

    #[test]
    fn rename_returns_definition_and_references() {
        let uri = "file:///demo.qvtr";
        let source = r#"
transformation Demo(source : SourceMM, target : TargetMM) {
  relation Base {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
  relation Derived overrides Base {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
}
"#;
        let mut documents = Documents::new();
        documents.insert(uri.to_owned(), document(uri, source));
        let base_offset = source.find("Base").expect("Base declaration");
        let (line, character) = position_at_offset(source, base_offset);
        let result = rename(
            &json!({
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
                "newName": "Root"
            }),
            &documents,
        )
        .expect("rename result");
        assert_eq!(
            result["changes"][uri]
                .as_array()
                .expect("workspace edit")
                .len(),
            2
        );
    }

    #[test]
    fn imported_symbols_support_cross_document_navigation_and_rename() {
        let imported_uri = "file:///workspace/base.qvtr";
        let source_uri = "file:///workspace/main.qvtr";
        let imported_source = r#"
transformation Base(source : SourceMM, target : TargetMM) {
  relation Shared {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
}
"#;
        let source = r#"
import 'base.qvtr';
transformation Main(source : SourceMM, target : TargetMM) {
  relation Derived overrides Shared {
    checkonly domain target t : TargetMM::Item {};
    enforce domain source s : SourceMM::Item {};
  }
}
"#;
        let mut documents = Documents::from([
            (
                imported_uri.to_owned(),
                document(imported_uri, imported_source),
            ),
            (source_uri.to_owned(), document(source_uri, source)),
        ]);
        let imports = HashMap::from([(
            source_uri.to_owned(),
            vec![ResolvedResource {
                uri: imported_uri.to_owned(),
                kind: ResourceKind::Module,
                alias: None,
                imported_names: None,
            }],
        )]);
        resolve_imported_references(&mut documents, &imports);
        assert!(documents[source_uri]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.relationOverrideDomains"));

        let reference_offset = source.find("Shared").expect("imported relation reference");
        let (line, character) = position_at_offset(source, reference_offset);
        let definition_result = definition(
            &json!({
                "textDocument": {"uri": source_uri},
                "position": {"line": line, "character": character}
            }),
            &documents,
        )
        .expect("definition result");
        assert_eq!(definition_result["uri"], imported_uri);

        let references_result = references(
            &json!({
                "textDocument": {"uri": source_uri},
                "position": {"line": line, "character": character},
                "context": {"includeDeclaration": true}
            }),
            &documents,
        )
        .expect("references result");
        assert_eq!(references_result.as_array().expect("references").len(), 2);

        let rename_result = rename(
            &json!({
                "textDocument": {"uri": source_uri},
                "position": {"line": line, "character": character},
                "newName": "Common"
            }),
            &documents,
        )
        .expect("rename result");
        assert_eq!(
            rename_result["changes"][imported_uri]
                .as_array()
                .expect("imported declaration edit")
                .len(),
            1
        );
        assert_eq!(
            rename_result["changes"][source_uri]
                .as_array()
                .expect("local reference edit")
                .len(),
            1
        );
    }

    #[test]
    fn completion_respects_selective_operational_imports() {
        let imported_uri = "file:///workspace/helpers.qvto";
        let source_uri = "file:///workspace/main.qvto";
        let imported_source =
            "transformation Helpers() { mapping Convert() {} mapping Normalize() {} }";
        let source = "from helpers import Convert;\nCon";
        let documents = Documents::from([
            (
                imported_uri.to_owned(),
                document(imported_uri, imported_source),
            ),
            (source_uri.to_owned(), document(source_uri, source)),
        ]);
        let imports = HashMap::from([(
            source_uri.to_owned(),
            vec![ResolvedResource {
                uri: imported_uri.to_owned(),
                kind: ResourceKind::Module,
                alias: None,
                imported_names: Some(vec!["Convert".to_owned()]),
            }],
        )]);
        let (line, character) = position_at_offset(source, source.len());
        let result = completion(
            &json!({
                "textDocument": {"uri": source_uri},
                "position": {"line": line, "character": character}
            }),
            &documents,
            &HashMap::new(),
            &imports,
        )
        .expect("completion result");
        let labels = result["items"]
            .as_array()
            .expect("completion items")
            .iter()
            .filter_map(|item| item["label"].as_str())
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Convert"));
        assert!(!labels.contains(&"Normalize"));
    }

    #[test]
    fn formatting_uses_brace_depth_for_indentation() {
        let uri = "file:///demo.qvto";
        let source = "transformation Demo() {\nmapping Convert() {}\n}\n";
        let document = document(uri, source);
        assert_eq!(
            format_document(&document, true, 2),
            "transformation Demo() {\n  mapping Convert() {}\n}\n"
        );
    }

    #[test]
    fn rename_rejects_non_identifiers() {
        let uri = "file:///demo.qvto";
        let mut documents = Documents::new();
        documents.insert(uri.to_owned(), document(uri, "transformation Demo() {}"));
        let error = rename(
            &json!({
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 15},
                "newName": "not valid"
            }),
            &documents,
        )
        .expect_err("invalid rename must fail");
        assert_eq!(error.code, -32602);
    }

    #[test]
    fn rename_rejects_reserved_words_and_collisions() {
        let uri = "file:///demo.qvto";
        let source = "transformation Demo() { mapping Alpha() {} mapping Beta() {} }";
        let mut documents = Documents::new();
        documents.insert(uri.to_owned(), document(uri, source));
        let offset = source.find("Alpha").expect("mapping declaration");
        let (line, character) = position_at_offset(source, offset);
        for (new_name, code) in [("mapping", -32602), ("Beta", -32803)] {
            let error = rename(
                &json!({
                    "textDocument": {"uri": uri},
                    "position": {"line": line, "character": character},
                    "newName": new_name
                }),
                &documents,
            )
            .expect_err("unsafe rename must fail");
            assert_eq!(error.code, code);
        }
    }
}
