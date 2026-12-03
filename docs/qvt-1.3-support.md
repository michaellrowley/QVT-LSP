# QVT 1.3 support and traceability

The normative target is the
[OMG QVT 1.3 specification](https://www.omg.org/spec/QVT/1.3/PDF). The grammar
sources are snapshots from QVT-Grammar commit
`35d7293d70d93bb7b7c517d856dfc47ba2566af9`; that project identifies its three
BNF grammars with QVT 1.3 clauses 7.13.4, 8.4.7, and 9.18. The mappings below
follow that upstream association. Parser smoke tests demonstrate that these
composed grammars build and accept representative snippets; they are not a
specification conformance suite.

| QVT area | Grammar source | Parsing | Current semantic coverage |
| --- | --- | --- | --- |
| Operational Mappings (§7.13.4) | `grammars/upstream/bnf/qvt_operational.bnf` | Generated Tree-sitter grammar, composed with the local lexical rules | Duplicate indexed declarations; local import loading and direct imported-symbol linking (including `from ... import` selection); explicit Ecore-backed mapping parameter classifier and feature checks |
| Relations (§8.4.7) | `grammars/upstream/bnf/qvt_relations.bnf` | Generated Tree-sitter grammar, composed with the OCL grammar | Duplicate indexed declarations, domain model references, minimum domain count, local/imported `overrides` resolution and domain-model sequence checks, plus explicit Ecore-backed classifier, feature, and domain/metamodel compatibility checks |
| Core (§9.18) | `grammars/upstream/bnf/qvt_core.bnf` | Generated Tree-sitter grammar, composed with the OCL grammar | Duplicate indexed declarations and cross-document linking for recognized transformation, mapping-refinement, and import references; no Core mapping or trace conformance checks |
| OCL productions referenced by QVT | `grammars/ocl/grammar.js` | Parsed through the composed Relations/Core grammars and Operational expression grammar | No OCL type checking, environment construction, or constraint evaluation |

## Editor capabilities

All dialects use full-document synchronization and publish syntax diagnostics.
The resolver loads relative and `file:` QVT modules transitively and reads
Ecore package metadata. Non-file model namespace URIs are matched against
workspace-local Ecore packages using the URI path or final segment; the server
does not fetch network resources or resolve platform/plugin classpaths.

The server provides keyword, in-file, direct-import symbol, and imported Ecore
classifier completion; hover; definitions; references and rename across the
loaded QVT dependency graph; document and workspace symbols; and indentation
formatting.

The symbol index is still structural and incomplete. Import selectors and
visibility rules are not modeled in every dialect, OCL lexical environments
and all QVT namespaces are not resolved, and only selected reference contexts
receive unresolved/ambiguous-name diagnostics. Rename and navigation apply to
indexed declarations in the loaded dependency graph; Ecore classifiers are
available for completion, hover, and conformance diagnostics but are not yet
first-class rename targets.

Explicit Ecore-backed Relations domain variables and Operational mapping
parameters carry types for classifier and property-chain checks. Relation
override validation compares declared domain model sequences. These checks are
useful conformance slices, not complete type inference or execution semantics.
The server does not validate arbitrary model instances, operation overloads,
all OCL expression types, mapping execution behavior, or the complete QVT-Core
trace semantics.

## Not yet implemented

The checks above are not a substitute for the QVT 1.3 semantics. The server
does not yet validate complete well-formedness rules, all metamodel
conformance, mapping/relation execution semantics, Core trace models, or OCL
types and expressions. It does not download arbitrary external resources or
resolve platform/plugin URIs. There is no comprehensive dialect conformance
corpus or reference-model test suite yet.
