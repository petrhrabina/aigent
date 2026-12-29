// The smallest grammar with something to colour: words, numbers, strings and comments.
module.exports = grammar({
  name: "ron",
  extras: ($) => [/\s/, $.comment],
  rules: {
    file: ($) => repeat($._value),
    _value: ($) => choice($.word, $.number, $.string, $.list),
    list: ($) => seq("(", repeat($._value), ")"),
    word: () => /[a-z]+/,
    number: () => /[0-9]+/,
    string: () => /"[^"\n]*"/,
    comment: () => /\/\/[^\n]*/,
  },
});
