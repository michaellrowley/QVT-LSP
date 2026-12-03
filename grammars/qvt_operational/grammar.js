// Defer validation until the external lexical rules have been supplied below.
const createGrammar = grammar;
globalThis.grammar = definition => definition;
const upstream = require("../upstream/generated/qvt_operational/grammar.js");
globalThis.grammar = createGrammar;
const upstreamRules = { ...upstream.rules };
delete upstreamRules.mapping_body;

module.exports = grammar({
  ...upstream,
  name: "qvt_operational",
  extras: $ => [/\s/, $.comment],
  word: $ => $.simpleNameCS,
  conflicts: $ => [
    [$.complex_type, $.complex_type_key],
    [$.return_exp],
    [$.raise_exp],
    [$.declarator],
    [$.declarator_list],
    [$.assign_exp],
    [$.log_exp],
    [$.expression_semi_list],
    [$.assign_exp, $.implies_exp],
    [$.assign_exp, $.mult_exp],
    [$.implies_exp, $.or_exp],
    [$.or_exp, $.and_exp],
    [$.and_exp, $.cmp_exp],
    [$.cmp_exp, $.additive_exp],
    [$.additive_exp, $.mult_exp],
    [$.mult_exp, $.unary_exp],
    [$.unary_exp, $.postfix_exp],
    [$.postfix_exp, $.primary_exp],
    [$.type_reference, $.primary_exp],
  ],
  rules: {
    ...upstreamRules,
    simpleNameCS: $ => /[a-zA-Z_][a-zA-Z0-9_]*/,
    feature_qualifier: $ => choice(
      $.stereotype_qualifier,
      seq(optional($.stereotype_qualifier), $.feature_key, repeat($.feature_key)),
    ),
    mapping_def: $ => seq(
      $.mapping_full_header,
      '{',
      optional($.init_section),
      optional($.population_section),
      optional($.end_section),
      '}',
      optional(';'),
    ),
    StringChar: $ => choice(/[^\\\r\n]/, seq('\\', /./)),
    INTEGER: $ => /[0-9]+/,
    FLOAT: $ => /[0-9]+\.[0-9]+([eE][+-]?[0-9]+)?|[0-9]+[eE][+-]?[0-9]+/,
    comment: $ => choice(
      seq('--', /[^\n]*/),
      seq('/*', /[^*]*\*+([^/*][^*]*\*+)*/, '/'),
    ),
  },
});
