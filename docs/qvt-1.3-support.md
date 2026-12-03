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
| Operational Mappings (§7.13.4) | `grammars/upstream/bnf/qvt_operational.bnf` | Generated Tree-sitter grammar, composed with the local lexical rules | Duplicate indexed declarations only; no mapping execution, type, model, or OCL conformance checks |
| Relations (§8.4.7) | `grammars/upstream/bnf/qvt_relations.bnf` | Generated Tree-sitter grammar, composed with the OCL grammar | Duplicate indexed declarations, local domain-model references, at least two domains per relation, and local `overrides` references when imports/extension are absent |
| Core (§9.18) | `grammars/upstream/bnf/qvt_core.bnf` | Generated Tree-sitter grammar, composed with the OCL grammar | Duplicate indexed declarations only; no mapping, trace, model, or OCL conformance checks |
| OCL productions referenced by QVT | `grammars/ocl/grammar.js` | Parsed through the composed Relations/Core grammars and Operational expression grammar | No OCL type checking, environment construction, or constraint evaluation |

## Editor capabilities

All dialects use full-document synchronization and publish syntax diagnostics.
The server also provides keyword/in-file symbol completion, symbol and keyword
hover, in-file definition/references/rename, document and workspace symbols,
and indentation formatting.

The current symbol index is intentionally structural. It does not resolve
imports, external resources, every QVT namespace, all relation pattern
variables, or OCL lexical scopes. Rename and navigation are therefore limited
to indexed declarations in the same open document. Formatting preserves
existing line breaks and token spacing; it only adjusts indentation and removes
trailing whitespace.

## Not yet implemented

The checks above are not a substitute for the QVT 1.3 semantics. The server
does not yet validate the complete well-formedness rules, metamodel conformance,
mapping/relation execution semantics, trace models, imported modules, or OCL
types and expressions. There is no comprehensive dialect conformance corpus
or reference-model test suite yet.
