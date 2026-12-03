use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, Parser};

use crate::{dialect::Dialect, grammar};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum SymbolKind {
    Transformation,
    Library,
    ModelType,
    Metamodel,
    Class,
    Enumeration,
    Typedef,
    Mapping,
    Relation,
    Helper,
    Query,
    Constructor,
    Model,
    Variable,
}

impl SymbolKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Transformation => "transformation",
            Self::Library => "library",
            Self::ModelType => "model type",
            Self::Metamodel => "metamodel",
            Self::Class => "class",
            Self::Enumeration => "enumeration",
            Self::Typedef => "type alias",
            Self::Mapping => "mapping",
            Self::Relation => "relation",
            Self::Helper => "helper",
            Self::Query => "query",
            Self::Constructor => "constructor",
            Self::Model => "model",
            Self::Variable => "variable",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Severity {
    Error,
}

#[derive(Clone, Debug)]
pub(crate) struct Diagnostic {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TokenKind {
    Identifier,
    Number,
    String,
    Punctuation,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum ResourceKind {
    Module,
    Model,
}

#[derive(Clone, Debug)]
pub(crate) struct ResourceReference {
    pub raw: String,
    pub kind: ResourceKind,
    pub is_unit: bool,
    pub alias: Option<String>,
    pub imported_names: Option<Vec<String>>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedResource {
    pub uri: String,
    pub kind: ResourceKind,
    pub alias: Option<String>,
    pub imported_names: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

#[derive(Clone, Debug)]
pub(crate) struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub start: usize,
    pub end: usize,
    pub scope: usize,
    pub declaration_token: usize,
    pub type_name: Option<String>,
    pub type_range: Option<(usize, usize)>,
    pub domain_model: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Occurrence {
    pub start: usize,
    pub end: usize,
    pub target_uri: String,
    pub symbol_index: usize,
}

#[derive(Clone)]
pub(crate) struct Document {
    pub uri: String,
    pub text: String,
    pub dialect: Dialect,
    pub tokens: Vec<Token>,
    pub symbols: Vec<Symbol>,
    pub occurrences: Vec<Occurrence>,
    pub resources: Vec<ResourceReference>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Document {
    pub fn offset_at_position(&self, line: u32, character: u32) -> usize {
        offset_at_position(&self.text, line, character)
    }

    pub fn position_at_offset(&self, offset: usize) -> (u32, u32) {
        position_at_offset(&self.text, offset)
    }

    pub fn token_at(&self, offset: usize) -> Option<(usize, &Token)> {
        self.tokens
            .iter()
            .enumerate()
            .find(|(_, token)| token.start <= offset && offset <= token.end)
    }

    pub fn occurrence_at(&self, offset: usize) -> Option<&Occurrence> {
        self.occurrences
            .iter()
            .find(|occurrence| occurrence.start <= offset && offset <= occurrence.end)
    }
}

pub(crate) fn analyze_document(uri: &str, text: &str) -> Result<Document, String> {
    let dialect = Dialect::from_uri(uri, text);
    let mut parser = Parser::new();
    parser
        .set_language(&grammar::language(dialect))
        .map_err(|error| format!("could not initialize {} grammar: {error}", dialect.name()))?;
    let tree = parser
        .parse(text, None)
        .ok_or_else(|| format!("{} parser was cancelled", dialect.name()))?;

    let tokens = tokenize(text);
    let (token_scopes, scope_parents) = assign_scopes(&tokens, text);
    let resources = collect_resource_references(dialect, &tokens, text, &token_scopes);
    let mut symbols = collect_symbols(dialect, &tokens, text, &token_scopes);
    let mut diagnostics = syntax_diagnostics(tree.root_node(), text);
    diagnostics.extend(semantic_diagnostics(
        dialect,
        &tokens,
        text,
        &token_scopes,
        &scope_parents,
        &symbols,
    ));

    let occurrences = resolve_occurrences(
        dialect,
        &tokens,
        text,
        uri,
        &token_scopes,
        &scope_parents,
        &symbols,
    );
    diagnostics = deduplicate_diagnostics(diagnostics);
    symbols.shrink_to_fit();

    Ok(Document {
        uri: uri.to_owned(),
        text: text.to_owned(),
        dialect,
        tokens,
        symbols,
        occurrences,
        resources,
        diagnostics,
    })
}

pub(crate) fn offset_at_position(text: &str, line: u32, character: u32) -> usize {
    let mut start = 0;
    for _ in 0..line {
        let Some(newline) = text[start..].find('\n') else {
            return text.len();
        };
        start += newline + 1;
    }

    let mut end = text[start..]
        .find('\n')
        .map_or(text.len(), |newline| start + newline);
    if end > start && text.as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }

    let wanted = character as usize;
    let mut units = 0;
    for (relative, character) in text[start..end].char_indices() {
        let next_units = units + character.len_utf16();
        if next_units > wanted {
            return start + relative;
        }
        if next_units == wanted {
            return start + relative + character.len_utf8();
        }
        units = next_units;
    }
    end
}

pub(crate) fn position_at_offset(text: &str, offset: usize) -> (u32, u32) {
    let target = offset.min(text.len());
    let mut line = 0;
    let mut character = 0;
    for (byte_offset, value) in text.char_indices() {
        if byte_offset >= target {
            break;
        }
        if value == '\n' {
            line += 1;
            character = 0;
        } else if value == '\r' && text.as_bytes().get(byte_offset + 1) == Some(&b'\n') {
            continue;
        } else {
            character += value.len_utf16() as u32;
        }
    }
    (line, character)
}

fn syntax_diagnostics(root: Node<'_>, source: &str) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        if node.is_error() || node.is_missing() {
            let range = node.byte_range();
            let excerpt = source
                .get(range.clone())
                .unwrap_or_default()
                .trim()
                .chars()
                .take(32)
                .collect::<String>();
            let message = if node.is_missing() {
                format!("Missing `{}`.", node.kind())
            } else if excerpt.is_empty() {
                "Unexpected syntax.".to_owned()
            } else {
                format!("Unexpected syntax `{excerpt}`.")
            };
            diagnostics.push(Diagnostic {
                start: range.start,
                end: range.end,
                severity: Severity::Error,
                code: "qvt.syntax",
                message,
            });
            continue;
        }

        for index in (0..node.child_count()).rev() {
            let child_index = u32::try_from(index).expect("Tree-sitter child index fits u32");
            if let Some(child) = node.child(child_index) {
                pending.push(child);
            }
        }
    }
    diagnostics
}

fn tokenize(source: &str) -> Vec<Token> {
    const OPERATORS: [&str; 17] = [
        "!->", "::=", "...", "::", "->", "++", "..", "<=", ">=", "<>", "==", ":=", "+=", "-=",
        "=>", "||", "&&",
    ];

    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"--") {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if bytes[index..].starts_with(b"/*") {
            index += 2;
            while index + 1 < bytes.len() && !bytes[index..].starts_with(b"*/") {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        if bytes[index] == b'\'' || bytes[index] == b'"' {
            let start = index;
            let quote = bytes[index];
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 1;
                    if index < bytes.len() {
                        index += char_width(bytes[index]);
                    }
                } else if bytes[index] == quote {
                    index += 1;
                    break;
                } else {
                    index += char_width(bytes[index]);
                }
            }
            tokens.push(Token {
                start,
                end: index,
                kind: TokenKind::String,
            });
            continue;
        }

        let start = index;
        let kind;
        if is_identifier_start(bytes[index]) {
            index += 1;
            while index < bytes.len() && is_identifier_continue(bytes[index]) {
                index += 1;
            }
            kind = TokenKind::Identifier;
        } else if bytes[index].is_ascii_digit() {
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'.' | b'_'))
            {
                index += 1;
            }
            kind = TokenKind::Number;
        } else {
            if let Some(operator) = OPERATORS
                .iter()
                .find(|operator| bytes[index..].starts_with(operator.as_bytes()))
            {
                index += operator.len();
            } else {
                index += char_width(bytes[index]);
            }
            kind = TokenKind::Punctuation;
        }
        tokens.push(Token {
            start,
            end: index,
            kind,
        });
    }
    tokens
}

fn char_width(first_byte: u8) -> usize {
    match first_byte {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_identifier_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn token_text<'a>(token: &Token, source: &'a str) -> &'a str {
    source.get(token.start..token.end).unwrap_or_default()
}

fn collect_resource_references(
    dialect: Dialect,
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
) -> Vec<ResourceReference> {
    let mut resources = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token_scopes[index] != 0 {
            continue;
        }
        match (dialect, token_text(token, source)) {
            (Dialect::Relations | Dialect::Core, "import") => {
                let end = (index + 1..tokens.len())
                    .find(|candidate| {
                        token_scopes[*candidate] == 0
                            && token_text(&tokens[*candidate], source) == ";"
                    })
                    .unwrap_or(tokens.len());
                if let Some(uri_index) = (index + 1..end).find(|candidate| {
                    tokens[*candidate].kind == TokenKind::String && token_scopes[*candidate] == 0
                }) {
                    let uri = &tokens[uri_index];
                    let alias = (index + 2 < uri_index
                        && tokens.get(index + 1).is_some_and(|candidate| {
                            candidate.kind == TokenKind::Identifier
                                && token_text(&tokens[index + 2], source) == ":"
                        }))
                    .then(|| token_text(&tokens[index + 1], source).to_owned());
                    resources.push(ResourceReference {
                        raw: string_contents(token_text(uri, source)),
                        kind: ResourceKind::Module,
                        is_unit: false,
                        alias,
                        imported_names: None,
                        start: uri.start,
                        end: uri.end,
                    });
                }
            }
            (Dialect::Operational, "import") => {
                let end = (index + 1..tokens.len())
                    .find(|candidate| {
                        token_scopes[*candidate] == 0
                            && token_text(&tokens[*candidate], source) == ";"
                    })
                    .unwrap_or(tokens.len());
                if let Some(reference) = resource_name(tokens, source, index + 1, end) {
                    resources.push(reference);
                }
            }
            (Dialect::Operational, "from") => {
                let Some(import_index) = (index + 1..tokens.len()).find(|candidate| {
                    token_scopes[*candidate] == 0
                        && token_text(&tokens[*candidate], source) == "import"
                }) else {
                    continue;
                };
                if let Some(mut reference) = resource_name(tokens, source, index + 1, import_index)
                {
                    let end = (import_index + 1..tokens.len())
                        .find(|candidate| {
                            token_scopes[*candidate] == 0
                                && token_text(&tokens[*candidate], source) == ";"
                        })
                        .unwrap_or(tokens.len());
                    reference.imported_names =
                        selected_import_names(tokens, source, import_index + 1, end);
                    resources.push(reference);
                }
            }
            (Dialect::Operational, "modeltype") => {
                let Some(uses_index) = (index + 1..tokens.len()).find(|candidate| {
                    token_scopes[*candidate] == 0
                        && matches!(
                            token_text(&tokens[*candidate], source),
                            "uses" | ";" | "where"
                        )
                }) else {
                    continue;
                };
                if token_text(&tokens[uses_index], source) != "uses" {
                    continue;
                }
                let end = (uses_index + 1..tokens.len())
                    .find(|candidate| {
                        token_scopes[*candidate] == 0
                            && matches!(token_text(&tokens[*candidate], source), "where" | ";")
                    })
                    .unwrap_or(tokens.len());
                let alias = tokens
                    .get(index + 1)
                    .filter(|candidate| candidate.kind == TokenKind::Identifier)
                    .map(|candidate| token_text(candidate, source).to_owned());
                for uri in tokens[uses_index + 1..end]
                    .iter()
                    .filter(|candidate| candidate.kind == TokenKind::String)
                {
                    resources.push(ResourceReference {
                        raw: string_contents(token_text(uri, source)),
                        kind: ResourceKind::Model,
                        is_unit: false,
                        alias: alias.clone(),
                        imported_names: None,
                        start: uri.start,
                        end: uri.end,
                    });
                }
            }
            _ => {}
        }
    }
    resources
}

fn resource_name(
    tokens: &[Token],
    source: &str,
    start: usize,
    end: usize,
) -> Option<ResourceReference> {
    let first = tokens.get(start)?;
    let last = tokens.get(end.checked_sub(1)?)?;
    if first.kind != TokenKind::Identifier {
        return None;
    }
    let raw = tokens[start..end]
        .iter()
        .map(|token| token_text(token, source))
        .collect::<String>();
    Some(ResourceReference {
        raw,
        kind: ResourceKind::Module,
        is_unit: true,
        alias: None,
        imported_names: None,
        start: first.start,
        end: last.end,
    })
}

fn selected_import_names(
    tokens: &[Token],
    source: &str,
    start: usize,
    end: usize,
) -> Option<Vec<String>> {
    let names = tokens[start..end]
        .iter()
        .filter(|token| token.kind == TokenKind::Identifier)
        .map(|token| token_text(token, source).to_owned())
        .collect::<Vec<_>>();
    (!names.is_empty()).then_some(names)
}

fn string_contents(value: &str) -> String {
    let Some(contents) = value.get(1..value.len().saturating_sub(1)) else {
        return value.to_owned();
    };
    contents.replace("\\'", "'").replace("\\\"", "\"")
}

fn assign_scopes(tokens: &[Token], source: &str) -> (Vec<usize>, Vec<Option<usize>>) {
    let mut scopes = vec![0; tokens.len()];
    let mut parents = vec![None];
    let mut stack = vec![0];

    for (index, token) in tokens.iter().enumerate() {
        match token_text(token, source) {
            "{" => {
                let parent = *stack.last().unwrap_or(&0);
                let new_scope = parents.len();
                parents.push(Some(parent));
                stack.push(new_scope);
                scopes[index] = new_scope;
            }
            "}" => {
                scopes[index] = *stack.last().unwrap_or(&0);
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            _ => scopes[index] = *stack.last().unwrap_or(&0),
        }
    }

    (scopes, parents)
}

fn collect_symbols(
    dialect: Dialect,
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    let mut declaration_tokens = HashSet::new();

    for (index, token) in tokens.iter().enumerate() {
        let text = token_text(token, source);
        let Some(kind) = declaration_kind(dialect, text) else {
            continue;
        };
        let mut name_index = index + 1;
        if kind == SymbolKind::Mapping {
            while name_index < tokens.len()
                && matches!(
                    token_text(&tokens[name_index], source),
                    "in" | "out" | "inout"
                )
            {
                name_index += 1;
            }
        }
        let Some(declaration) = scoped_name_end(tokens, source, name_index) else {
            continue;
        };
        push_symbol(
            &mut symbols,
            &mut declaration_tokens,
            declaration,
            kind,
            token_scopes[index],
            (None, None),
            (tokens, source),
        );
    }

    if dialect == Dialect::Operational {
        collect_operational_classifier_symbols(
            tokens,
            source,
            token_scopes,
            &mut symbols,
            &mut declaration_tokens,
        );
        collect_operational_parameters(
            tokens,
            source,
            token_scopes,
            &mut symbols,
            &mut declaration_tokens,
        );
    }
    if dialect == Dialect::Relations {
        collect_relation_symbols(
            tokens,
            source,
            token_scopes,
            &mut symbols,
            &mut declaration_tokens,
        );
    }

    symbols
}

fn declaration_kind(dialect: Dialect, value: &str) -> Option<SymbolKind> {
    use SymbolKind::*;
    match (dialect, value) {
        (_, "transformation") => Some(Transformation),
        (Dialect::Operational, "library") => Some(Library),
        (Dialect::Operational, "modeltype") => Some(ModelType),
        (Dialect::Operational, "metamodel" | "package") => Some(Metamodel),
        (Dialect::Operational, "enum") => Some(Enumeration),
        (Dialect::Operational, "typedef") => Some(Typedef),
        (Dialect::Operational, "helper") => Some(Helper),
        (Dialect::Operational, "query") => Some(Query),
        (Dialect::Operational, "constructor") => Some(Constructor),
        (Dialect::Operational, "mapping") => Some(Mapping),
        (Dialect::Relations, "relation") => Some(Relation),
        (Dialect::Relations, "query") => Some(Query),
        (Dialect::Core, "map") => Some(Mapping),
        (Dialect::Core, "query") => Some(Query),
        _ => None,
    }
}

fn scoped_name_end(tokens: &[Token], source: &str, start: usize) -> Option<usize> {
    if tokens.get(start)?.kind != TokenKind::Identifier {
        return None;
    }
    let mut index = start;
    while index + 2 < tokens.len()
        && token_text(&tokens[index + 1], source) == "::"
        && tokens[index + 2].kind == TokenKind::Identifier
    {
        index += 2;
    }
    Some(index)
}

fn type_annotation_after_colon(
    tokens: &[Token],
    source: &str,
    colon: usize,
    limit: usize,
) -> Option<(String, usize, usize)> {
    let mut start = colon + 1;
    if start < limit && token_text(&tokens[start], source) == "{" {
        start += 1;
    }
    let mut end = start;
    if tokens.get(end)?.kind != TokenKind::Identifier {
        return None;
    }
    while end + 2 < limit
        && token_text(&tokens[end + 1], source) == "::"
        && tokens[end + 2].kind == TokenKind::Identifier
    {
        end += 2;
    }
    let name = tokens[start..=end]
        .iter()
        .map(|token| token_text(token, source))
        .collect::<String>();
    Some((name, tokens[start].start, tokens[end].end))
}

fn push_symbol(
    symbols: &mut Vec<Symbol>,
    declaration_tokens: &mut HashSet<usize>,
    token_index: usize,
    kind: SymbolKind,
    scope: usize,
    annotation: (Option<(String, usize, usize)>, Option<String>),
    token_source: (&[Token], &str),
) {
    if !declaration_tokens.insert(token_index) {
        return;
    }
    let (tokens, source) = token_source;
    let (type_annotation, domain_model) = annotation;
    let token = &tokens[token_index];
    symbols.push(Symbol {
        name: token_text(token, source).to_owned(),
        kind,
        start: token.start,
        end: token.end,
        scope,
        declaration_token: token_index,
        type_name: type_annotation.as_ref().map(|(name, _, _)| name.clone()),
        type_range: type_annotation.map(|(_, start, end)| (start, end)),
        domain_model,
    });
}

fn collect_operational_classifier_symbols(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    symbols: &mut Vec<Symbol>,
    declaration_tokens: &mut HashSet<usize>,
) {
    for (index, token) in tokens.iter().enumerate() {
        let kind = match token_text(token, source) {
            "class" | "datatype" | "primitive" | "exception" => Some(SymbolKind::Class),
            "enum" => Some(SymbolKind::Enumeration),
            _ => None,
        };
        let Some(kind) = kind else {
            continue;
        };
        if let Some(name_index) = scoped_name_end(tokens, source, index + 1) {
            push_symbol(
                symbols,
                declaration_tokens,
                name_index,
                kind,
                token_scopes[index],
                (None, None),
                (tokens, source),
            );
        }
    }
}

fn collect_operational_parameters(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    symbols: &mut Vec<Symbol>,
    declaration_tokens: &mut HashSet<usize>,
) {
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(
            token_text(token, source),
            "mapping" | "helper" | "query" | "constructor"
        ) {
            continue;
        }
        let mut name_start = index + 1;
        while name_start < tokens.len()
            && matches!(
                token_text(&tokens[name_start], source),
                "in" | "out" | "inout"
            )
        {
            name_start += 1;
        }
        let Some(name_end) = scoped_name_end(tokens, source, name_start) else {
            continue;
        };
        let Some(open_signature) = (name_end + 1..tokens.len())
            .find(|candidate| token_text(&tokens[*candidate], source) == "(")
        else {
            continue;
        };
        let Some(close_signature) = matching_delimiter(tokens, source, open_signature, "(", ")")
        else {
            continue;
        };
        let Some(open_body) = operational_body_open(tokens, source, close_signature + 1) else {
            continue;
        };
        let body_scope = token_scopes[open_body];

        for (start, end) in
            comma_separated_segments(tokens, source, open_signature + 1, close_signature)
        {
            let mut parameter_start = start;
            while parameter_start < end
                && matches!(
                    token_text(&tokens[parameter_start], source),
                    "in" | "out" | "inout"
                )
            {
                parameter_start += 1;
            }
            let Some(colon) = (parameter_start..end)
                .find(|candidate| token_text(&tokens[*candidate], source) == ":")
            else {
                continue;
            };
            let Some(parameter_name) = scoped_name_end(tokens, source, parameter_start) else {
                continue;
            };
            if parameter_name >= colon {
                continue;
            }
            let type_annotation = type_annotation_after_colon(tokens, source, colon, end);
            push_symbol(
                symbols,
                declaration_tokens,
                parameter_name,
                SymbolKind::Variable,
                body_scope,
                (type_annotation, None),
                (tokens, source),
            );
        }
    }
}

fn operational_body_open(tokens: &[Token], source: &str, start: usize) -> Option<usize> {
    let mut index = start;
    while index < tokens.len() {
        match token_text(&tokens[index], source) {
            ";" => return None,
            "when" | "where" => {
                let open_block = (index + 1..tokens.len())
                    .find(|candidate| token_text(&tokens[*candidate], source) == "{")?;
                let close_block = matching_delimiter(tokens, source, open_block, "{", "}")?;
                index = close_block + 1;
            }
            "{" => return Some(index),
            _ => index += 1,
        }
    }
    None
}

fn collect_relation_symbols(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    symbols: &mut Vec<Symbol>,
    declaration_tokens: &mut HashSet<usize>,
) {
    for (index, token) in tokens.iter().enumerate() {
        if token_text(token, source) != "transformation" {
            continue;
        }
        let Some(name_end) = scoped_name_end(tokens, source, index + 1) else {
            continue;
        };
        let Some(open_paren) = (name_end + 1..tokens.len())
            .find(|candidate| token_text(&tokens[*candidate], source) == "(")
        else {
            continue;
        };
        let Some(close_paren) = matching_delimiter(tokens, source, open_paren, "(", ")") else {
            continue;
        };
        let Some(open_body) = (close_paren + 1..tokens.len())
            .find(|candidate| token_text(&tokens[*candidate], source) == "{")
        else {
            continue;
        };
        let body_scope = token_scopes[open_body];

        for (start, end) in comma_separated_segments(tokens, source, open_paren + 1, close_paren) {
            let Some(colon) =
                (start..end).find(|candidate| token_text(&tokens[*candidate], source) == ":")
            else {
                continue;
            };
            if start < colon && tokens[start].kind == TokenKind::Identifier {
                let type_annotation = type_annotation_after_colon(tokens, source, colon, end);
                push_symbol(
                    symbols,
                    declaration_tokens,
                    start,
                    SymbolKind::Model,
                    body_scope,
                    (type_annotation, None),
                    (tokens, source),
                );
            }
        }
    }

    for (index, token) in tokens.iter().enumerate() {
        if token_text(token, source) != "relation" {
            continue;
        }
        let Some(name_end) = scoped_name_end(tokens, source, index + 1) else {
            continue;
        };
        let Some(open_body) = (name_end + 1..tokens.len())
            .find(|candidate| token_text(&tokens[*candidate], source) == "{")
        else {
            continue;
        };
        let Some(close_body) = matching_delimiter(tokens, source, open_body, "{", "}") else {
            continue;
        };

        collect_relation_variables(
            tokens,
            source,
            token_scopes,
            open_body,
            close_body,
            symbols,
            declaration_tokens,
        );
    }
}

fn collect_relation_variables(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    open_body: usize,
    close_body: usize,
    symbols: &mut Vec<Symbol>,
    declaration_tokens: &mut HashSet<usize>,
) {
    let body_scope = token_scopes[open_body];
    let mut index = open_body + 1;
    while index < close_body {
        if token_scopes[index] != body_scope {
            index += 1;
            continue;
        }
        let end = (index..close_body)
            .find(|candidate| {
                token_scopes[*candidate] == body_scope
                    && token_text(&tokens[*candidate], source) == ";"
            })
            .unwrap_or(close_body);

        if starts_relation_domain(tokens, source, index) {
            collect_relation_domain_variables(
                tokens,
                source,
                token_scopes,
                (index, end),
                body_scope,
                symbols,
                declaration_tokens,
            );
            if end == close_body {
                break;
            }
            index = end + 1;
            continue;
        }

        let colon = (index..end).find(|candidate| {
            token_scopes[*candidate] == body_scope && token_text(&tokens[*candidate], source) == ":"
        });
        if let Some(colon) = colon {
            let type_annotation = type_annotation_after_colon(tokens, source, colon, end);
            let mut candidate = index;
            while candidate < colon {
                if tokens[candidate].kind == TokenKind::Identifier {
                    push_symbol(
                        symbols,
                        declaration_tokens,
                        candidate,
                        SymbolKind::Variable,
                        body_scope,
                        (type_annotation.clone(), None),
                        (tokens, source),
                    );
                } else if token_text(&tokens[candidate], source) != "," {
                    break;
                }
                candidate += 1;
            }
        }
        if end == close_body {
            break;
        }
        index = end + 1;
    }
}

fn collect_relation_domain_variables(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    range: (usize, usize),
    body_scope: usize,
    symbols: &mut Vec<Symbol>,
    declaration_tokens: &mut HashSet<usize>,
) {
    let (start, end) = range;
    let mut domain_index = start;
    while domain_index < end
        && matches!(
            token_text(&tokens[domain_index], source),
            "checkonly" | "enforce"
        )
    {
        domain_index += 1;
    }
    let primitive = domain_index < end && token_text(&tokens[domain_index], source) == "primitive";
    if primitive {
        domain_index += 1;
    }
    if domain_index >= end || token_text(&tokens[domain_index], source) != "domain" {
        return;
    }

    let templates_start = domain_index + 1 + usize::from(!primitive);
    let domain_model = (!primitive)
        .then(|| tokens.get(domain_index + 1))
        .flatten()
        .filter(|token| token.kind == TokenKind::Identifier)
        .map(|token| token_text(token, source).to_owned());

    for (template_start, template_end) in
        comma_separated_segments(tokens, source, templates_start, end)
    {
        let colon = (template_start..template_end).find(|candidate| {
            token_scopes[*candidate] == body_scope && token_text(&tokens[*candidate], source) == ":"
        });
        let Some(colon) = colon else {
            continue;
        };
        if template_start >= colon || tokens[template_start].kind != TokenKind::Identifier {
            continue;
        }
        let type_annotation = type_annotation_after_colon(tokens, source, colon, template_end);
        push_symbol(
            symbols,
            declaration_tokens,
            template_start,
            SymbolKind::Variable,
            body_scope,
            (type_annotation, domain_model.clone()),
            (tokens, source),
        );
    }
}

fn starts_relation_domain(tokens: &[Token], source: &str, index: usize) -> bool {
    match token_text(&tokens[index], source) {
        "domain" | "primitive" => true,
        "checkonly" | "enforce" => tokens
            .get(index + 1)
            .is_some_and(|next| token_text(next, source) == "domain"),
        _ => false,
    }
}

fn comma_separated_segments(
    tokens: &[Token],
    source: &str,
    start: usize,
    end: usize,
) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    let mut segment_start = start;
    let mut parens = 0;
    let mut braces = 0;
    let mut brackets = 0;
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token_text(token, source) {
            "(" => parens += 1,
            ")" => parens = (parens - 1).max(0),
            "{" => braces += 1,
            "}" => braces = (braces - 1).max(0),
            "[" => brackets += 1,
            "]" => brackets = (brackets - 1).max(0),
            "," if parens == 0 && braces == 0 && brackets == 0 => {
                result.push((segment_start, index));
                segment_start = index + 1;
            }
            _ => {}
        }
    }
    if segment_start < end {
        result.push((segment_start, end));
    }
    result
}

fn next_identifier(tokens: &[Token], start: usize) -> Option<usize> {
    (start..tokens.len()).find(|index| tokens[*index].kind == TokenKind::Identifier)
}

fn matching_delimiter(
    tokens: &[Token],
    source: &str,
    open: usize,
    left: &str,
    right: &str,
) -> Option<usize> {
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token_text(token, source) {
            value if value == left => depth += 1,
            value if value == right => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn relation_domain_models(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    body_scope: usize,
    open_body: usize,
    close_body: usize,
) -> Vec<Option<String>> {
    (open_body + 1..close_body)
        .filter(|candidate| {
            token_scopes[*candidate] == body_scope
                && token_text(&tokens[*candidate], source) == "domain"
        })
        .map(|candidate| {
            if candidate > 0 && token_text(&tokens[candidate - 1], source) == "primitive" {
                None
            } else {
                next_identifier(tokens, candidate + 1)
                    .map(|model| token_text(&tokens[model], source).to_owned())
            }
        })
        .collect()
}

fn relation_domain_signature_for_symbol(
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    symbol: &Symbol,
) -> Option<Vec<Option<String>>> {
    let open_body = (symbol.declaration_token + 1..tokens.len())
        .find(|candidate| token_text(&tokens[*candidate], source) == "{")?;
    let close_body = matching_delimiter(tokens, source, open_body, "{", "}")?;
    let body_scope = token_scopes[open_body];
    Some(relation_domain_models(
        tokens,
        source,
        token_scopes,
        body_scope,
        open_body,
        close_body,
    ))
}

fn relation_domain_signature(document: &Document, symbol: &Symbol) -> Option<Vec<Option<String>>> {
    let (token_scopes, _) = assign_scopes(&document.tokens, &document.text);
    relation_domain_signature_for_symbol(&document.tokens, &document.text, &token_scopes, symbol)
}

fn semantic_diagnostics(
    dialect: Dialect,
    tokens: &[Token],
    source: &str,
    token_scopes: &[usize],
    scope_parents: &[Option<usize>],
    symbols: &[Symbol],
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut declarations: HashMap<(SymbolKind, &str, usize), &Symbol> = HashMap::new();
    for symbol in symbols {
        let key = (symbol.kind, symbol.name.as_str(), symbol.scope);
        match declarations.entry(key) {
            std::collections::hash_map::Entry::Occupied(_) => {
                diagnostics.push(Diagnostic {
                    start: symbol.start,
                    end: symbol.end,
                    severity: Severity::Error,
                    code: "qvt.duplicateSymbol",
                    message: format!(
                        "Duplicate {} `{}` in the same scope.",
                        symbol.kind.label(),
                        symbol.name
                    ),
                });
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(symbol);
            }
        }
    }

    if dialect == Dialect::Relations {
        let external_relations_possible = tokens
            .iter()
            .any(|token| matches!(token_text(token, source), "import" | "extends"));
        for (index, token) in tokens.iter().enumerate() {
            if token_text(token, source) == "overrides" {
                let Some(reference) = next_identifier(tokens, index + 1) else {
                    continue;
                };
                let name = token_text(&tokens[reference], source);
                let scope = token_scopes[reference];
                if !external_relations_possible
                    && !symbols.iter().any(|symbol| {
                        symbol.kind == SymbolKind::Relation
                            && symbol.name == name
                            && scope_is_visible(symbol.scope, scope, scope_parents)
                    })
                {
                    diagnostics.push(Diagnostic {
                        start: tokens[reference].start,
                        end: tokens[reference].end,
                        severity: Severity::Error,
                        code: "qvt.unknownRelation",
                        message: format!("Relation `{name}` is not declared in this module."),
                    });
                }
            }

            if token_text(token, source) != "relation" {
                continue;
            }
            let Some(name_index) = scoped_name_end(tokens, source, index + 1) else {
                continue;
            };
            let Some(open_body) = (name_index + 1..tokens.len())
                .find(|candidate| token_text(&tokens[*candidate], source) == "{")
            else {
                continue;
            };
            let Some(close_body) = matching_delimiter(tokens, source, open_body, "{", "}") else {
                continue;
            };
            let body_scope = token_scopes[open_body];
            let domains = (open_body + 1..close_body)
                .filter(|candidate| {
                    token_scopes[*candidate] == body_scope
                        && token_text(&tokens[*candidate], source) == "domain"
                })
                .count();
            if domains < 2 {
                diagnostics.push(Diagnostic {
                    start: tokens[name_index].start,
                    end: tokens[name_index].end,
                    severity: Severity::Error,
                    code: "qvt.relationDomains",
                    message: format!(
                        "Relation `{}` must declare at least two domains.",
                        token_text(&tokens[name_index], source)
                    ),
                });
            }

            if let Some(overrides_index) = (name_index + 1..open_body)
                .find(|candidate| token_text(&tokens[*candidate], source) == "overrides")
            {
                if let Some(reference) = next_identifier(tokens, overrides_index + 1) {
                    let base_name = token_text(&tokens[reference], source);
                    let base = symbols.iter().find(|symbol| {
                        symbol.kind == SymbolKind::Relation
                            && symbol.name == base_name
                            && scope_is_visible(
                                symbol.scope,
                                token_scopes[reference],
                                scope_parents,
                            )
                    });
                    if let Some(base) = base {
                        let current_domains = relation_domain_models(
                            tokens,
                            source,
                            token_scopes,
                            body_scope,
                            open_body,
                            close_body,
                        );
                        let base_domains = relation_domain_signature_for_symbol(
                            tokens,
                            source,
                            token_scopes,
                            base,
                        );
                        if base_domains
                            .as_ref()
                            .is_some_and(|domains| *domains != current_domains)
                        {
                            diagnostics.push(Diagnostic {
                                start: tokens[reference].start,
                                end: tokens[reference].end,
                                severity: Severity::Error,
                                code: "qvt.relationOverrideDomains",
                                message: format!(
                                    "Overriding relation `{}` must preserve the domain model sequence of `{base_name}`.",
                                    token_text(&tokens[name_index], source)
                                ),
                            });
                        }
                    }
                }
            }

            for candidate in open_body + 1..close_body {
                if token_scopes[candidate] != body_scope
                    || token_text(&tokens[candidate], source) != "domain"
                {
                    continue;
                }
                if candidate > 0 && token_text(&tokens[candidate - 1], source) == "primitive" {
                    continue;
                }
                let Some(model_index) = next_identifier(tokens, candidate + 1) else {
                    continue;
                };
                let model_name = token_text(&tokens[model_index], source);
                if !symbols.iter().any(|symbol| {
                    symbol.kind == SymbolKind::Model
                        && symbol.name == model_name
                        && scope_is_visible(symbol.scope, body_scope, scope_parents)
                }) {
                    diagnostics.push(Diagnostic {
                        start: tokens[model_index].start,
                        end: tokens[model_index].end,
                        severity: Severity::Error,
                        code: "qvt.unknownModel",
                        message: format!(
                            "Model `{model_name}` is not declared in the transformation header."
                        ),
                    });
                }
            }
        }
    }

    diagnostics
}

fn resolve_occurrences(
    dialect: Dialect,
    tokens: &[Token],
    source: &str,
    uri: &str,
    token_scopes: &[usize],
    scope_parents: &[Option<usize>],
    symbols: &[Symbol],
) -> Vec<Occurrence> {
    let declarations: HashMap<usize, usize> = symbols
        .iter()
        .enumerate()
        .map(|(symbol_index, symbol)| (symbol.declaration_token, symbol_index))
        .collect();
    let mut occurrences = Vec::new();
    for (token_index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Identifier {
            continue;
        }
        let Some(symbol_index) = declarations.get(&token_index).copied().or_else(|| {
            let name = token_text(token, source);
            let expected = expected_reference_kind(dialect, tokens, source, token_index);
            symbols
                .iter()
                .enumerate()
                .filter(|(_, symbol)| {
                    symbol.name == name
                        && expected.is_none_or(|kind| symbol.kind == kind)
                        && scope_is_visible(symbol.scope, token_scopes[token_index], scope_parents)
                })
                .min_by_key(|(_, symbol)| {
                    scope_distance(symbol.scope, token_scopes[token_index], scope_parents)
                        .unwrap_or(usize::MAX)
                })
                .map(|(index, _)| index)
        }) else {
            continue;
        };
        occurrences.push(Occurrence {
            start: token.start,
            end: token.end,
            target_uri: uri.to_owned(),
            symbol_index,
        });
    }
    occurrences
}

pub(crate) fn resolve_imported_references(
    documents: &mut HashMap<String, Document>,
    imports: &HashMap<String, Vec<ResolvedResource>>,
) {
    let indexed_symbols = documents
        .iter()
        .map(|(uri, document)| {
            (
                uri.clone(),
                document
                    .symbols
                    .iter()
                    .enumerate()
                    .map(|(index, symbol)| (symbol.name.clone(), symbol.kind, symbol.scope, index))
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<HashMap<_, _>>();
    let relation_signatures = documents
        .iter()
        .flat_map(|(uri, document)| {
            document
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, symbol)| symbol.kind == SymbolKind::Relation)
                .filter_map(move |(index, symbol)| {
                    relation_domain_signature(document, symbol)
                        .map(|signature| ((uri.clone(), index), signature))
                })
        })
        .collect::<HashMap<_, _>>();
    let document_uris = documents.keys().cloned().collect::<Vec<_>>();

    for uri in document_uris {
        let Some(document) = documents.get_mut(&uri) else {
            continue;
        };
        let Some(imported_resources) = imports.get(&uri) else {
            continue;
        };
        let mut existing_ranges = document
            .occurrences
            .iter()
            .map(|occurrence| (occurrence.start, occurrence.end))
            .collect::<HashSet<_>>();
        let mut new_diagnostics = Vec::new();

        for (token_index, token) in document.tokens.iter().enumerate() {
            if token.kind != TokenKind::Identifier
                || !existing_ranges.insert((token.start, token.end))
            {
                continue;
            }
            let name = token_text(token, &document.text);
            let expected = expected_reference_kind(
                document.dialect,
                &document.tokens,
                &document.text,
                token_index,
            );
            let mut candidates = imported_resources
                .iter()
                .filter(|resource| resource.kind == ResourceKind::Module)
                .filter(|resource| {
                    resource
                        .imported_names
                        .as_ref()
                        .is_none_or(|names| names.iter().any(|imported| imported == name))
                })
                .flat_map(|resource| {
                    indexed_symbols
                        .get(&resource.uri)
                        .into_iter()
                        .flatten()
                        .filter(move |(symbol_name, kind, _, _)| {
                            symbol_name == name && expected.is_none_or(|expected| *kind == expected)
                        })
                        .map(move |(_, kind, scope, symbol_index)| {
                            (resource.uri.as_str(), *kind, *scope, *symbol_index)
                        })
                })
                .collect::<Vec<_>>();
            candidates.sort_unstable_by(|left, right| (left.0, left.3).cmp(&(right.0, right.3)));
            candidates.dedup_by(|left, right| left.0 == right.0 && left.3 == right.3);

            match candidates.as_slice() {
                [(target_uri, _, _, symbol_index)] => {
                    document.occurrences.push(Occurrence {
                        start: token.start,
                        end: token.end,
                        target_uri: (*target_uri).to_owned(),
                        symbol_index: *symbol_index,
                    });
                    if expected == Some(SymbolKind::Relation)
                        && token_index > 0
                        && token_text(&document.tokens[token_index - 1], &document.text)
                            == "overrides"
                    {
                        let current_relation = document
                            .symbols
                            .iter()
                            .filter(|symbol| {
                                symbol.kind == SymbolKind::Relation
                                    && symbol.declaration_token < token_index
                            })
                            .max_by_key(|symbol| symbol.declaration_token);
                        let current_signature = current_relation
                            .and_then(|symbol| relation_domain_signature(document, symbol));
                        let target_signature =
                            relation_signatures.get(&(target_uri.to_string(), *symbol_index));
                        if let (Some(current), Some(target), Some(current_relation)) =
                            (current_signature, target_signature, current_relation)
                        {
                            if &current != target {
                                new_diagnostics.push(Diagnostic {
                                    start: token.start,
                                    end: token.end,
                                    severity: Severity::Error,
                                    code: "qvt.relationOverrideDomains",
                                    message: format!(
                                        "Overriding relation `{}` must preserve the domain model sequence of `{name}`.",
                                        current_relation.name
                                    ),
                                });
                            }
                        }
                    }
                }
                [] => {
                    if let Some(
                        expected @ (SymbolKind::Relation
                        | SymbolKind::Mapping
                        | SymbolKind::Transformation),
                    ) = expected
                    {
                        let diagnosed_here = document.diagnostics.iter().any(|diagnostic| {
                            diagnostic.start == token.start
                                && diagnostic.end == token.end
                                && matches!(
                                    diagnostic.code,
                                    "qvt.unknownRelation" | "qvt.unresolvedReference"
                                )
                        });
                        let resource_failed = document.diagnostics.iter().any(|diagnostic| {
                            matches!(
                                diagnostic.code,
                                "qvt.unresolvedResource"
                                    | "qvt.unreadableResource"
                                    | "qvt.invalidModuleResource"
                            )
                        });
                        if !diagnosed_here && !resource_failed {
                            new_diagnostics.push(Diagnostic {
                                start: token.start,
                                end: token.end,
                                severity: Severity::Error,
                                code: "qvt.unresolvedReference",
                                message: format!(
                                    "{} `{name}` is not declared in this module or its imports.",
                                    expected.label()
                                ),
                            });
                        }
                    }
                }
                _ if expected.is_some() => new_diagnostics.push(Diagnostic {
                    start: token.start,
                    end: token.end,
                    severity: Severity::Error,
                    code: "qvt.ambiguousSymbol",
                    message: format!(
                        "Reference `{name}` matches multiple imported {} declarations.",
                        expected.expect("guarded by expected.is_some()").label()
                    ),
                }),
                _ => {}
            }
        }

        document.diagnostics.extend(new_diagnostics);
        document.diagnostics = deduplicate_diagnostics(std::mem::take(&mut document.diagnostics));
    }
}

fn expected_reference_kind(
    dialect: Dialect,
    tokens: &[Token],
    source: &str,
    token_index: usize,
) -> Option<SymbolKind> {
    let previous = token_index
        .checked_sub(1)
        .map(|index| token_text(&tokens[index], source));
    if dialect == Dialect::Operational && previous == Some("extends") {
        return token_index.checked_sub(2).and_then(|kind| {
            match token_text(&tokens[kind], source) {
                "transformation" => Some(SymbolKind::Transformation),
                "library" => Some(SymbolKind::Library),
                _ => None,
            }
        });
    }
    match (dialect, previous) {
        (Dialect::Relations, Some("domain")) => Some(SymbolKind::Model),
        (Dialect::Relations, Some("overrides")) => Some(SymbolKind::Relation),
        (Dialect::Relations, Some("extends")) => Some(SymbolKind::Transformation),
        (Dialect::Operational, Some("refines")) => Some(SymbolKind::Mapping),
        (Dialect::Core, Some("refines")) => Some(SymbolKind::Mapping),
        (Dialect::Core, Some("in")) => Some(SymbolKind::Transformation),
        (Dialect::Core, Some("extends")) => Some(SymbolKind::Transformation),
        _ => None,
    }
}

fn scope_is_visible(
    declaration_scope: usize,
    reference_scope: usize,
    parents: &[Option<usize>],
) -> bool {
    scope_distance(declaration_scope, reference_scope, parents).is_some()
}

fn scope_distance(
    declaration_scope: usize,
    mut reference_scope: usize,
    parents: &[Option<usize>],
) -> Option<usize> {
    let mut distance = 0;
    loop {
        if reference_scope == declaration_scope {
            return Some(distance);
        }
        reference_scope = parents.get(reference_scope).copied().flatten()?;
        distance += 1;
    }
}

fn deduplicate_diagnostics(mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diagnostics.sort_by(|left, right| {
        (left.start, left.end, left.code, &left.message).cmp(&(
            right.start,
            right.end,
            right.code,
            &right.message,
        ))
    });
    diagnostics.dedup_by(|left, right| {
        left.start == right.start
            && left.end == right.end
            && left.code == right.code
            && left.message == right.message
    });
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPERATIONAL: &str = r#"
transformation Demo() {
  mapping Convert() {}
}
"#;

    const RELATIONS: &str = r#"
transformation Demo(source : SourceMM, target : TargetMM) {
  relation Convert {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
}
"#;

    const CORE: &str = r#"
transformation Demo { source; target; }
map Convert in Demo {
  source() {}
  target() {}
  where () {}
}
"#;

    #[test]
    fn parses_each_qvt_dialect() {
        for (uri, source) in [
            ("file:///demo.qvto", OPERATIONAL),
            ("file:///demo.qvtr", RELATIONS),
            ("file:///demo.qvtc", CORE),
        ] {
            let document = analyze_document(uri, source).expect("initialize parser");
            let syntax_errors: Vec<_> = document
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "qvt.syntax")
                .collect();
            assert!(
                syntax_errors.is_empty(),
                "{} parse errors: {syntax_errors:#?}",
                document.dialect.name()
            );
            assert!(
                document.diagnostics.is_empty(),
                "{} unexpected diagnostics: {:#?}",
                document.dialect.name(),
                document.diagnostics
            );
        }
    }

    #[test]
    fn reports_unknown_relation_domain_models() {
        let source = r#"
transformation Demo(source : SourceMM, target : TargetMM) {
  relation Convert {
    checkonly domain missing s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
}
"#;
        let document = analyze_document("file:///demo.qvtr", source).expect("initialize parser");
        assert!(document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.unknownModel"));
    }

    #[test]
    fn reports_relations_with_fewer_than_two_domains() {
        let source = r#"
transformation Demo(source : SourceMM, target : TargetMM) {
  relation Convert {
    checkonly domain source s : SourceMM::Item {};
  }
}
"#;
        let document = analyze_document("file:///demo.qvtr", source).expect("initialize parser");
        assert!(document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.relationDomains"));
    }

    #[test]
    fn primitive_relation_domains_are_not_resolved_as_models() {
        let source = r#"
transformation Demo(source : SourceMM) {
  relation Convert {
    checkonly domain source s : SourceMM::Item {};
    primitive domain value : Integer;
  }
}
"#;
        let document = analyze_document("file:///demo.qvtr", source).expect("initialize parser");
        assert!(!document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.unknownModel"));
    }

    #[test]
    fn indexes_relation_variables_in_their_relation_scope() {
        let source = r#"
transformation Demo(source : SourceMM, target : TargetMM) {
  relation Convert {
    local : Integer;
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
    where { local = 1; }
  }
}
"#;
        let document = analyze_document("file:///demo.qvtr", source).expect("initialize parser");
        let variable = document
            .symbols
            .iter()
            .position(|symbol| symbol.kind == SymbolKind::Variable && symbol.name == "local")
            .expect("local relation variable");
        assert_eq!(
            document
                .occurrences
                .iter()
                .filter(|occurrence| {
                    occurrence.target_uri == document.uri && occurrence.symbol_index == variable
                })
                .count(),
            2
        );
        assert!(!document
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code == "qvt.duplicateSymbol" }));
    }

    #[test]
    fn resolves_relation_override_references() {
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
        let document = analyze_document("file:///demo.qvtr", source).expect("initialize parser");
        let symbol = document
            .symbols
            .iter()
            .position(|symbol| symbol.kind == SymbolKind::Relation && symbol.name == "Base")
            .expect("base relation");
        assert_eq!(
            document
                .occurrences
                .iter()
                .filter(|occurrence| {
                    occurrence.target_uri == document.uri && occurrence.symbol_index == symbol
                })
                .count(),
            2
        );
    }

    #[test]
    fn reports_relation_override_domain_mismatches() {
        let source = r#"
transformation Demo(source : SourceMM, target : TargetMM) {
  relation Base {
    checkonly domain source s : SourceMM::Item {};
    enforce domain target t : TargetMM::Item {};
  }
  relation Derived overrides Base {
    checkonly domain target t : TargetMM::Item {};
    enforce domain source s : SourceMM::Item {};
  }
}
"#;
        let document = analyze_document("file:///demo.qvtr", source).expect("analyze module");
        assert!(document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.relationOverrideDomains"));
    }

    #[test]
    fn reports_tree_sitter_syntax_errors() {
        let document = analyze_document("file:///broken.qvto", "transformation Demo( {")
            .expect("initialize parser");
        assert!(document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "qvt.syntax"));
    }

    #[test]
    fn maps_lsp_positions_using_utf16_units() {
        let text = "a😀b\nsecond";
        assert_eq!(offset_at_position(text, 0, 3), "a😀".len());
        assert_eq!(position_at_offset(text, "a😀".len()), (0, 3));
        let windows_text = "ab\r\nc";
        assert_eq!(position_at_offset(windows_text, 3), (0, 2));
        assert_eq!(position_at_offset(windows_text, 4), (1, 0));
    }

    #[test]
    fn detects_dialect_from_extension() {
        assert_eq!(
            Dialect::from_uri("file:///model.qvtr", OPERATIONAL),
            Dialect::Relations
        );
        assert_eq!(
            Dialect::from_uri("file:///model.qvtc", OPERATIONAL),
            Dialect::Core
        );
    }

    #[test]
    fn collects_module_and_model_resource_references() {
        let relations = analyze_document(
            "file:///workspace/relations.qvtr",
            &format!("import 'lib/base.qvtr';\n{RELATIONS}"),
        )
        .expect("relations document");
        assert_eq!(relations.resources.len(), 1);
        assert_eq!(relations.resources[0].raw, "lib/base.qvtr");
        assert_eq!(relations.resources[0].kind, ResourceKind::Module);

        let operational = analyze_document(
            "file:///workspace/operational.qvto",
            "import demo.helpers;\nmodeltype Source uses pkg('models/source.ecore');",
        )
        .expect("operational document");
        assert_eq!(operational.resources.len(), 2);
        assert_eq!(operational.resources[0].raw, "demo.helpers");
        assert_eq!(operational.resources[0].kind, ResourceKind::Module);
        assert_eq!(operational.resources[1].raw, "models/source.ecore");
        assert_eq!(operational.resources[1].kind, ResourceKind::Model);
        assert_eq!(operational.resources[1].alias.as_deref(), Some("Source"));
    }

    #[test]
    fn collects_import_aliases_and_selective_imports() {
        let relations = analyze_document(
            "file:///workspace/relations.qvtr",
            "import SourceMM: 'models/source.ecore';",
        )
        .expect("relations document");
        assert_eq!(relations.resources[0].alias.as_deref(), Some("SourceMM"));

        let operational = analyze_document(
            "file:///workspace/main.qvto",
            "from demo.helpers import Convert, Normalize;",
        )
        .expect("operational document");
        assert_eq!(operational.resources[0].raw, "demo.helpers");
        assert_eq!(
            operational.resources[0].imported_names.as_deref(),
            Some(&["Convert".to_owned(), "Normalize".to_owned()][..])
        );
    }

    #[test]
    fn indexes_typed_operational_mapping_parameters() {
        let document = analyze_document(
            "file:///workspace/mapping.qvto",
            r#"
modeltype SourceMM uses 'models/source.ecore';
transformation Demo() {
  mapping Convert(in item : SourceMM::Book) {}
}
"#,
        )
        .expect("analyze operational module");
        let parameter = document
            .symbols
            .iter()
            .find(|symbol| symbol.kind == SymbolKind::Variable && symbol.name == "item")
            .expect("typed mapping parameter");
        assert_eq!(parameter.type_name.as_deref(), Some("SourceMM::Book"));
    }
}
