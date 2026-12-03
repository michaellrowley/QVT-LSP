// Defer validation until the QVT and OCL grammars have been composed.
const createGrammar = grammar;
globalThis.grammar = definition => definition;
const upstream = require("../upstream/generated/qvt_core/grammar.js");
const ocl = require("../ocl/grammar.js");
globalThis.grammar = createGrammar;
const oclRules = { ...ocl.rules };
delete oclRules.source_file;
const upstreamRules = { ...upstream.rules };
for (const rule of [
  "BottomPattern",
  "DomainBottomPattern",
  "DomainGuardPattern",
  "GuardPattern",
  "MiddleBottomPattern",
  "MiddleGuardPattern",
]) {
  delete upstreamRules[rule];
}

const guardPattern = $ => seq(
  optional(seq($.Variable, repeat(seq(",", $.Variable)))),
  optional(seq("|", repeat1(seq($.Predicate, ";")))),
);
const bottomPattern = $ => seq(
  optional(seq(
    choice($.Variable, $.RealizedVariable),
    repeat(seq(",", choice($.Variable, $.RealizedVariable))),
  )),
  optional(seq(
    "|",
    repeat1(seq(choice($.Constraint, $.EnforcementOperation), ";")),
  )),
);

module.exports = grammar({
  ...ocl,
  name: "qvt_core",
  word: $ => $.simpleNameCS,
  conflicts: $ => [[
    $.property_call,
    $.ocl_is_undefined,
    $.ocl_is_invalid,
    $.ocl_is_kind_of,
    $.ocl_is_type_of,
    $.ocl_as_type,
    $.OclExpressionCS,
  ]],
  rules: {
    ...upstreamRules,
    ...oclRules,
    simpleNameCS: $ => /[a-zA-Z_][a-zA-Z0-9_]*/,
    identifier: $ => $.simpleNameCS,
    Transformation: $ => seq(
      'transformation',
      $.TransformationName,
      '{',
      repeat(choice(';', seq($.Direction, ';'))),
      '}',
      optional(seq(
        'extends',
        $.TransformationName,
        repeat(seq(',', $.TransformationName)),
      )),
    ),
    Direction: $ => {
      const imports = seq(
        'imports',
        $.PackageName,
        repeat(seq(',', $.PackageName)),
      );
      const uses = seq(
        'uses',
        $.DirectionName,
        repeat(seq(',', $.DirectionName)),
      );
      return choice(
        $.DirectionName,
        imports,
        uses,
        seq($.DirectionName, imports, optional(uses)),
        seq($.DirectionName, uses),
        seq(imports, uses),
      );
    },
    Mapping: $ => seq(
      optional("abstract"),
      "map",
      $.MappingName,
      optional(seq("in", $.TransformationName)),
      optional(seq("refines", $.MappingName)),
      "{",
      repeat(seq(
        seq(optional("check"), optional("enforce")),
        $.DirectionName,
        "(",
        guardPattern($),
        ")",
        "{",
        bottomPattern($),
        "}",
      )),
      "where",
      "(",
      guardPattern($),
      ")",
      "{",
      bottomPattern($),
      "}",
      repeat($.ComposedMapping),
      "}",
    ),
    ComposedMapping: $ => seq(
      "map",
      optional($.MappingName),
      optional(seq("refines", $.MappingName)),
      "{",
      repeat(seq(
        seq(optional("check"), optional("enforce")),
        $.DirectionName,
        "(",
        guardPattern($),
        ")",
        "{",
        bottomPattern($),
        "}",
      )),
      "where",
      "(",
      guardPattern($),
      ")",
      "{",
      bottomPattern($),
      "}",
      repeat($.ComposedMapping),
      "}",
    ),
    pathNameCS: $ => $.path_name,
    PathNameCS: $ => $.path_name,
    typeCS: $ => $.type_expression,
    OclExpressionCS: $ => $._expression,
    OperationCallExpCS: $ => $.property_call,
    ParameterName: $ => $.simpleNameCS,
    StringChar: $ => /[^\\\r\n]/,
  },
});
