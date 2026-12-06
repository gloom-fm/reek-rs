# frozen_string_literal: true

# Tree oracle: parses files exactly as Reek 6.5.0 does (Reek::Source::SourceCode
# with Parser::CurrentRuby and Reek's builder) and writes one JSON record per
# file with the dressed tree, in the format `reek-rs --dump-ast` writes.
#
#   bundle exec ruby ast_oracle.rb FILE...
#
# Record: {"path": ..., "error": null | "Reek::Errors::SyntaxError", "ast": NODE}
# NODE:   [type, [CHILD, ...], LOC, [comment text, ...]]
# LOC:    null | [begin_pos, end_pos, line, last_line, heredoc?]
#         (positions are character offsets in the CRLF-normalized source)
# CHILD:  NODE | null | {"sym": ...} | {"str": ...} | {"strx": hex bytes}
#         | {"int": ...} | {"float": ...} | {"rational": ...} | {"complex": ...}

$VERBOSE = nil
require "json"
require "pathname"
gem "reek", "6.5.0"
gem "parser", "3.3.14.0"
require "reek"

def literal(value)
  case value
  when nil then nil
  when Symbol then { "sym" => text(value.to_s) }
  when String
    value.dup.force_encoding(Encoding::UTF_8).valid_encoding? ? { "str" => value.dup.force_encoding(Encoding::UTF_8) } : { "strx" => value.unpack1("H*") }
  when Integer then { "int" => value.to_s }
  when Float then { "float" => value.to_s }
  when Rational then { "rational" => value.to_s }
  when Complex then { "complex" => value.to_s }
  else { "other" => value.inspect }
  end
end

def text(string)
  string = string.dup.force_encoding(Encoding::UTF_8)
  string.valid_encoding? ? string : string.unpack1("H*")
end

def location(node)
  loc = node.loc
  return nil unless loc && loc.expression

  expression = loc.expression
  [expression.begin_pos, expression.end_pos, loc.line, loc.last_line, loc.is_a?(Parser::Source::Map::Heredoc)]
end

def dump(node)
  return literal(node) unless node.is_a?(Parser::AST::Node)

  comments = node.instance_variable_get(:@comments) || []
  [node.type.to_s, node.children.map { |child| dump(child) }, location(node), comments.map { |c| text(c.text) }]
end

ARGV.each do |path|
  record =
    begin
      source = Reek::Source::SourceCode.from(Pathname.new(path))
      { "path" => path, "error" => nil, "ast" => dump(source.syntax_tree) }
    rescue EncodingError
      { "path" => path, "error" => "Reek::Errors::EncodingError" }
    rescue Parser::SyntaxError
      { "path" => path, "error" => "Reek::Errors::SyntaxError" }
    rescue StandardError => e
      { "path" => path, "error" => "Reek::Errors::IncomprehensibleSourceError", "cause" => "#{e.class}: #{e.message}" }
    end
  puts JSON.generate(record, max_nesting: false)
end
