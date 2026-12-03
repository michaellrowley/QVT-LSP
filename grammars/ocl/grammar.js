module.exports = grammar({
  name: 'ocl',

  extras: $ => [
    /\s/,
    $.comment,
  ],

  word: $ => $.identifier,

  precedences: $ => [
    [
      'call',
      'unary',
      'multiplicative',
      'additive',
      'relational',
      'equality',
      'and',
      'or',
      'xor',
      'implies',
    ],
  ],

  rules: {
    // ========================================
    // Top-level
    // ========================================

    source_file: $ => choice(
      repeat1($._definition),
      $._expression
    ),

    _definition: $ => choice(
      $.package_declaration,
      $.context_declaration,
    ),

    package_declaration: $ => seq(
      'package', $.path_name,
      repeat($._definition),
      'endpackage'
    ),

    context_declaration: $ => seq(
      'context', $.context_type,
      repeat($.constraint_or_definition)
    ),

    context_type: $ => choice(
      prec(2, $.operation_context),
      prec(1, $.property_context),
      $.classifier_context,
    ),

    classifier_context: $ => $.path_name,

    operation_context: $ => seq(
      $.path_name, '::', $.operation_signature
    ),

    property_context: $ => seq(
      $.path_name, '::', $.identifier, ':', $.type_expression
    ),

    constraint_or_definition: $ => choice(
      $.invariant,
      $.precondition,
      $.postcondition,
      $.body_expression,
      $.initial_expression,
      $.derived_expression,
      $.definition,
    ),

    // ========================================
    // Constraints
    // ========================================

    invariant: $ => seq(
      'inv', optional($.constraint_name), ':', field('body', $._expression)
    ),

    precondition: $ => seq(
      'pre', optional($.constraint_name), ':', field('body', $._expression)
    ),

    postcondition: $ => seq(
      'post', optional($.constraint_name), ':', field('body', $._expression)
    ),

    body_expression: $ => seq(
      'body', optional($.constraint_name), ':', field('body', $._expression)
    ),

    initial_expression: $ => seq(
      'init', ':', field('body', $._expression)
    ),

    derived_expression: $ => seq(
      'derive', ':', field('body', $._expression)
    ),

    definition: $ => seq(
      'def', optional($.constraint_name), ':',
      choice($.operation_definition, $.attribute_definition)
    ),

    constraint_name: $ => $.identifier,

    // ========================================
    // Expressions
    // ========================================

    _expression: $ => choice(
      $.literal,
      $.self_expression,
      $.variable_expression,
      $.property_call,
      $.collection_operation,
      $.iterator_expression,
      $.binary_expression,
      $.unary_expression,
      $.if_expression,
      $.let_expression,
      $.parenthesized_expression,
      $.type_expression_,
      $.message_expression,
    ),

    // Literals
    literal: $ => choice(
      $.integer_literal,
      $.real_literal,
      $.string_literal,
      $.unlimited_natural_literal,
      $.boolean_literal,
      $.null_literal,
      $.invalid_literal,
      $.collection_literal,
      $.tuple_literal,
      $.enum_literal,
    ),

    integer_literal: $ => /[0-9]+/,

    real_literal: $ => /[0-9]+\.[0-9]+([eE][+-]?[0-9]+)?/,

    unlimited_natural_literal: $ => token(prec(1, '*')),

    string_literal: $ => seq(
      "'",
      repeat(choice(
        /[^'\\]/,
        $.escape_sequence,
      )),
      "'"
    ),

    escape_sequence: $ => /\\[nrtbf'"\\]/,

    boolean_literal: $ => choice('true', 'false'),

    null_literal: $ => 'null',

    invalid_literal: $ => 'invalid',

    collection_literal: $ => seq(
      field('kind', $.collection_kind),
      '{',
      optional($.collection_literal_parts),
      '}'
    ),

    collection_kind: $ => choice(
      'Set', 'OrderedSet', 'Bag', 'Sequence', 'Collection'
    ),

    collection_literal_parts: $ => seq(
      $.collection_literal_part,
      repeat(seq(',', $.collection_literal_part))
    ),

    collection_literal_part: $ => choice(
      $._expression,
      $.collection_range,
    ),

    collection_range: $ => seq(
      field('start', $._expression), '..', field('end', $._expression)
    ),

    tuple_literal: $ => seq(
      'Tuple', '{',
      $.tuple_literal_parts,
      '}'
    ),

    tuple_literal_parts: $ => seq(
      $.tuple_literal_part,
      repeat(seq(',', $.tuple_literal_part))
    ),

    tuple_literal_part: $ => seq(
      $.identifier,
      optional(seq(':', $.type_expression)),
      '=',
      field('value', $._expression)
    ),

    enum_literal: $ => seq(
      field('type', $.path_name),
      '::',
      field('literal', $.identifier)
    ),

    // Self and variables
    self_expression: $ => 'self',

    variable_expression: $ => $.identifier,

    // Property and operation calls
    property_call: $ => prec.left('call', seq(
      field('source', $._expression),
      choice('.', '->'),
      field('name', $.identifier),
      optional(field('arguments', $.argument_list))
    )),

    argument_list: $ => seq(
      '(',
      optional(seq($._expression, repeat(seq(',', $._expression)))),
      ')'
    ),

    // Collection operations
    collection_operation: $ => prec.left('call', seq(
      field('source', $._expression),
      '->',
      field('name', $.collection_operation_name),
      field('arguments', $.argument_list)
    )),

    collection_operation_name: $ => choice(
      // Query operations
      'size', 'isEmpty', 'notEmpty', 'count',
      'includes', 'excludes', 'includesAll', 'excludesAll',
      'sum', 'min', 'max', 'product',
      'selectByKind', 'selectByType',

      // Element access
      'first', 'last', 'at', 'indexOf',

      // Conversion
      'asSet', 'asOrderedSet', 'asBag', 'asSequence',
      'flatten',

      // Set operations
      'union', 'intersection', 'including', 'excluding',
      'symmetricDifference',

      // Sequence operations
      'append', 'prepend', 'insertAt', 'subSequence', 'subOrderedSet',
      'reverse',
    ),

    // Iterator expressions
    iterator_expression: $ => prec.left('call', seq(
      field('source', $._expression),
      '->',
      field('name', $.iterator_name),
      '(',
      choice(
        seq(
          field('variables', $.iterator_variables),
          ';',
          field('accumulator', $.iterate_accumulator),
          '|',
          field('body', $._expression)
        ),
        seq(
          optional(field('variables', $.iterator_variables)),
          '|',
          field('body', $._expression)
        ),
        field('body', $._expression),
      ),
      ')'
    )),

    iterator_name: $ => choice(
      'forAll', 'exists', 'one', 'any',
      'select', 'reject', 'collect', 'collectNested',
      'isUnique', 'sortedBy', 'closure',
      'iterate',
    ),

    iterator_variables: $ => seq(
      $.iterator_variable,
      repeat(seq(',', $.iterator_variable))
    ),

    iterator_variable: $ => seq(
      $.identifier,
      optional(seq(':', $.type_expression))
    ),

    iterate_accumulator: $ => seq(
      field('name', $.identifier),
      optional(seq(':', $.type_expression)),
      '=',
      field('init', $._expression)
    ),

    // Binary expressions
    binary_expression: $ => choice(
      prec.left('implies', seq($._expression, 'implies', $._expression)),
      prec.left('xor', seq($._expression, 'xor', $._expression)),
      prec.left('or', seq($._expression, 'or', $._expression)),
      prec.left('and', seq($._expression, 'and', $._expression)),
      prec.left('equality', seq($._expression, '=', $._expression)),
      prec.left('equality', seq($._expression, '<>', $._expression)),
      prec.left('relational', seq($._expression, '<', $._expression)),
      prec.left('relational', seq($._expression, '<=', $._expression)),
      prec.left('relational', seq($._expression, '>', $._expression)),
      prec.left('relational', seq($._expression, '>=', $._expression)),
      prec.left('additive', seq($._expression, '+', $._expression)),
      prec.left('additive', seq($._expression, '-', $._expression)),
      prec.left('multiplicative', seq($._expression, '*', $._expression)),
      prec.left('multiplicative', seq($._expression, '/', $._expression)),
      prec.left('multiplicative', seq($._expression, 'mod', $._expression)),
      prec.left('multiplicative', seq($._expression, 'div', $._expression)),
    ),

    // Unary expressions
    unary_expression: $ => prec.right('unary', choice(
      seq('not', $._expression),
      seq('-', $._expression),
    )),

    // If expression
    if_expression: $ => seq(
      'if', field('condition', $._expression),
      'then', field('then', $._expression),
      'else', field('else', $._expression),
      'endif'
    ),

    // Let expression
    let_expression: $ => prec.right(seq(
      'let',
      $.let_variable,
      repeat(seq(',', $.let_variable)),
      'in',
      field('body', $._expression)
    )),

    let_variable: $ => seq(
      $.identifier,
      optional(seq(':', $.type_expression)),
      '=',
      field('value', $._expression)
    ),

    // Parenthesized
    parenthesized_expression: $ => seq('(', $._expression, ')'),

    // Type expressions
    type_expression_: $ => choice(
      $.ocl_is_undefined,
      $.ocl_is_invalid,
      $.ocl_is_kind_of,
      $.ocl_is_type_of,
      $.ocl_as_type,
    ),

    ocl_is_undefined: $ => prec.left('call', seq(field('source', $._expression), '.', 'oclIsUndefined', '(', ')')),
    ocl_is_invalid: $ => prec.left('call', seq(field('source', $._expression), '.', 'oclIsInvalid', '(', ')')),
    ocl_is_kind_of: $ => prec.left('call', seq(field('source', $._expression), '.', 'oclIsKindOf', '(', $.type_expression, ')')),
    ocl_is_type_of: $ => prec.left('call', seq(field('source', $._expression), '.', 'oclIsTypeOf', '(', $.type_expression, ')')),
    ocl_as_type: $ => prec.left('call', seq(field('source', $._expression), '.', 'oclAsType', '(', $.type_expression, ')')),

    // ========================================
    // Types
    // ========================================

    type_expression: $ => choice(
      $.primitive_type,
      $.collection_type,
      $.tuple_type,
      $.path_name,
    ),

    primitive_type: $ => choice(
      'Boolean', 'Integer', 'Real', 'String', 'UnlimitedNatural',
      'OclAny', 'OclVoid', 'OclInvalid',
    ),

    collection_type: $ => seq(
      $.collection_kind,
      optional(seq('(', $.type_expression, ')'))
    ),

    tuple_type: $ => seq(
      'Tuple',
      '(',
      $.tuple_type_parts,
      ')'
    ),

    tuple_type_parts: $ => seq(
      $.tuple_type_part,
      repeat(seq(',', $.tuple_type_part))
    ),

    tuple_type_part: $ => seq(
      $.identifier, ':', $.type_expression
    ),

    // ========================================
    // Common
    // ========================================

    path_name: $ => prec.left(seq(
      $.identifier,
      repeat(seq('::', $.identifier))
    )),

    identifier: $ => /[a-zA-Z_][a-zA-Z0-9_]*/,

    comment: $ => choice(
      seq('--', /[^\n]*/),
      seq('/*', /[^*]*\*+([^/*][^*]*\*+)*/, '/'),
    ),

    operation_signature: $ => seq(
      $.identifier,
      '(',
      optional($.parameter_list),
      ')',
      optional(seq(':', $.type_expression))
    ),

    parameter_list: $ => seq(
      $.parameter,
      repeat(seq(',', $.parameter))
    ),

    parameter: $ => seq(
      $.identifier, ':', $.type_expression
    ),

    operation_definition: $ => seq(
      $.identifier,
      '(',
      optional($.parameter_list),
      ')',
      ':',
      $.type_expression,
      '=',
      $._expression
    ),

    attribute_definition: $ => seq(
      $.identifier,
      ':',
      $.type_expression,
      '=',
      $._expression
    ),

    message_expression: $ => prec.left('call', seq(
      $._expression,
      choice('^^', '^'),
      $.identifier,
      $.argument_list
    )),
  }
});
