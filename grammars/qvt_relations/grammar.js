// Defer validation until the QVT and OCL grammars have been composed.
const createGrammar = grammar;
globalThis.grammar = definition => definition;
const upstream = require("../upstream/generated/qvt_relations/grammar.js");
const ocl = require("../ocl/grammar.js");
globalThis.grammar = createGrammar;
const oclRules = { ...ocl.rules };
delete oclRules.source_file;

module.exports = grammar({
  ...ocl,
  name: "qvt_relations",
  word: $ => $.simpleNameCS,
  rules: {
    ...upstream.rules,
    ...oclRules,
    simpleNameCS: $ => /[a-zA-Z_][a-zA-Z0-9_]*/,
    identifier: $ => $.simpleNameCS,
    pathNameCS: $ => $.path_name,
    PathNameCS: $ => $.path_name,
    typeCS: $ => $.type_expression,
    OclExpressionCS: $ => $._expression,
    OperationCallExpCS: $ => $.property_call,
    CollectionTypeIdentifierCS: $ => $.collection_kind,
    StringChar: $ => /[^\\\r\n]/,
  },
});
