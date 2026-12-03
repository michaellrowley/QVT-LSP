# QVT-LSP

A Rust Language Server Protocol (LSP) server for OMG QVT 1.3. It reuses the
Operational, Relations, and Core grammar sources from
[QVT-Grammar](https://github.com/michaellrowley/QVT-Grammar) and an OCL grammar
for the OCL productions referenced by QVT.

> **Support status:** this is an early, useful editing baseline, not a complete
> implementation of the QVT 1.3 specification. Parsing and editor features are
> available for all three dialects, but semantic analysis does not yet cover the
> full QVT/OCL type, model, and transformation semantics. See
> [Support and limitations](#support-and-limitations).

## Run

The server communicates over standard input/output:

```sh
cargo run --release
```

For development and tests:

```sh
cargo test
```

The build script generates the Tree-sitter parsers from the composed grammar
sources and compiles them into the server. No Tree-sitter CLI installation is
required.

## Dialects and features

The server selects a dialect by file extension:

| Extension | Dialect |
| --- | --- |
| `.qvto` | QVT Operational Mappings |
| `.qvtr` | QVT Relations |
| `.qvtc` | QVT Core |

For other extensions, it uses lightweight keyword detection and defaults to
Operational Mappings when the dialect is ambiguous.

Implemented LSP features:

- Full-document open/change/close synchronization and push diagnostics.
- Tree-sitter syntax diagnostics for each dialect.
- Local QVT module imports and external Ecore package metadata, including
  transitive imports and workspace Ecore lookup by package namespace URI.
- Semantic diagnostics for duplicate declarations, selected Relations rules,
  imported relation references, relation override domain compatibility, and
  explicit Ecore-backed classifier/feature conformance.
- Keyword, in-file, direct-import symbol, and imported Ecore classifier
  completion; hover for indexed symbols, classifiers, and dialect keywords.
- Definitions, references, and rename across the loaded QVT dependency graph
  for indexed declarations.
- Document/workspace symbols.
- Conservative indentation formatting that preserves line breaks and
  non-leading token spacing.

## Support and limitations

The grammar sources cover the three QVT dialects and reference OCL productions.
The LSP now resolves local QVT module imports and Ecore package resources.
Relative paths and `file:` URIs are supported; a non-file model namespace URI
is matched to a local workspace Ecore package, but arbitrary network and
platform/plugin resource loading are not performed. QVT module resources must
also be available as local files.

The server still does **not** implement the complete OMG QVT 1.3 semantic
definition. Name resolution is limited to indexed declarations and direct
imports in recognized reference contexts. Type/conformance checks cover
explicit Ecore-backed Relations domain types and Operational mapping parameters,
including feature access chains, but do not provide full OCL inference,
operation overload resolution, or general model validation. Relations override
checks compare the domain model sequence; they do not prove execution
equivalence. QVT Core and many mapping/relation execution rules remain
unchecked, and symbol indexing does not represent every dialect-specific
namespace or lexical scope.
- Formatting only normalizes indentation and trailing whitespace; it is not a
  canonical QVT formatter.

The target specification is [OMG QVT 1.3](https://www.omg.org/spec/QVT/1.3/PDF).
The vendored QVT BNF is attributed to QVT-Grammar and is mapped by that project
to the QVT clauses 7.13.4, 8.4.7, and 9.18. The BNF is not a substitute for
specification-driven semantic validation. See
[`docs/qvt-1.3-support.md`](docs/qvt-1.3-support.md) for dialect-by-dialect
traceability and implementation status.

## Grammar provenance and licensing

See [`grammars/upstream/README.md`](grammars/upstream/README.md) for the exact
source revisions, generation workflow, attribution, and licensing notes.
In particular, QVT-Grammar had no declared license at the pinned revision.
This repository does not assign a license to those grammar assets; permission
to redistribute them should be confirmed with the rights holder. The OCL
grammar's EPL-2.0 license and notice are preserved alongside it.
No project-level license has been selected for the new Rust code yet.
