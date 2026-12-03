#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Dialect {
    Operational,
    Relations,
    Core,
}

impl Dialect {
    pub fn from_uri(uri: &str, text: &str) -> Self {
        let path = uri.split(['?', '#']).next().unwrap_or(uri);
        let extension = path.rsplit('/').next().unwrap_or(path).rsplit('.').next();

        match extension.map(str::to_ascii_lowercase).as_deref() {
            Some("qvto") => Self::Operational,
            Some("qvtr") => Self::Relations,
            Some("qvtc") => Self::Core,
            _ => {
                let tokens = text.split(|character: char| {
                    !(character.is_ascii_alphanumeric() || character == '_')
                });
                let mut has_relation = false;
                let mut has_operational = false;
                let mut has_core = false;
                for token in tokens {
                    match token {
                        "relation" | "domain" => has_relation = true,
                        "modeltype" | "mapping" | "library" | "helper" => {
                            has_operational = true;
                        }
                        "map" => has_core = true,
                        _ => {}
                    }
                }

                if has_relation && !has_operational {
                    Self::Relations
                } else if has_core && !has_operational {
                    Self::Core
                } else {
                    Self::Operational
                }
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Operational => "QVT-Operational",
            Self::Relations => "QVT-Relations",
            Self::Core => "QVT-Core",
        }
    }

    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Operational => &[
                "access",
                "abstract",
                "blackbox",
                "break",
                "case",
                "class",
                "compute",
                "constructor",
                "continue",
                "default",
                "derived",
                "datatype",
                "do",
                "elif",
                "else",
                "endif",
                "end",
                "enum",
                "except",
                "extends",
                "forEach",
                "forOne",
                "from",
                "helper",
                "if",
                "in",
                "inout",
                "init",
                "import",
                "invalid",
                "iterate",
                "library",
                "literal",
                "log",
                "main",
                "mapping",
                "metamodel",
                "modeltype",
                "new",
                "object",
                "opposites",
                "out",
                "package",
                "population",
                "primitive",
                "property",
                "raise",
                "readonly",
                "references",
                "return",
                "query",
                "static",
                "switch",
                "tag",
                "then",
                "try",
                "uses",
                "var",
                "when",
                "while",
                "refines",
                "transformation",
                "true",
                "false",
                "null",
                "not",
                "and",
                "or",
                "xor",
                "implies",
                "div",
                "mod",
                "where",
            ],
            Self::Relations => &[
                "abstract",
                "and",
                "checkonly",
                "default_values",
                "domain",
                "enforce",
                "else",
                "endif",
                "extends",
                "false",
                "if",
                "import",
                "implementedby",
                "implies",
                "invalid",
                "key",
                "let",
                "not",
                "null",
                "opposite",
                "overrides",
                "primitive",
                "query",
                "relation",
                "self",
                "then",
                "top",
                "transformation",
                "true",
                "when",
                "where",
                "xor",
                "or",
            ],
            Self::Core => &[
                "abstract",
                "and",
                "check",
                "create",
                "delete",
                "default",
                "else",
                "enforce",
                "endif",
                "extends",
                "false",
                "if",
                "import",
                "imports",
                "implies",
                "in",
                "invalid",
                "let",
                "map",
                "not",
                "null",
                "or",
                "query",
                "realize",
                "refines",
                "self",
                "then",
                "transformation",
                "true",
                "uses",
                "where",
                "xor",
            ],
        }
    }
}
