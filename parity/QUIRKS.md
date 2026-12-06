# Reek behavior that ReekRs matches on purpose

These look like bugs or surprises, but Reek 6.5.0 does them, so ReekRs does
too. Each is covered by a fixture in `parity/fixtures/` or a test in
`test/test_reek_rs.rb`.

| Behavior | Cause in Reek | Covered by |
| --- | --- | --- |
| `# :reek::UtilityFunction` (two colons) is ignored, and the smell is still reported. | `CONFIGURATION_REGEX` is `:reek:(\w+)(:?\s*)(\{.*?\})?`; `\w+` cannot start with `:`, so nothing matches. | `quirks/comment_double_colon.rb` |
| `# :reek:BaseDetector { exclude: [] }` is accepted and does nothing. | `SmellDetectors.const_get("BaseDetector")` finds the base class, whose `configuration_keys` are `enabled` and `exclude`. | `quirks/comment_base_detector.rb` |
| `# :reek:UtilityFunction { enabled: :no }` raises `GarbageDetectorConfigurationInCommentError`. | libyaml reads a plain scalar that starts with `:` inside a flow mapping as a syntax error. | `errors/comment_symbol_value.rb` |
| `# :reek:FeatureEnvy { enabled: 2020-01-01 }` raises `IncomprehensibleSourceError`. | `YAML.safe_load` refuses the `Date` the value loads as, and that error is not one of Reek's. | `errors/comment_unexpected.rb` |
| A Windows-1252 file with byte 0x81, 0x8D, 0x8F, 0x90 or 0x9D raises `EncodingError`; so does any Windows-1258 file with a non-ASCII byte. | Ruby's tables leave those Windows-1252 bytes undefined, and Ruby has no Windows-1258 to UTF-8 converter. | `errors/windows_1252_undefined.rb`, `errors/windows_1258.rb` |
| `Examiner.new(StringIO.new(code))` raises `IncomprehensibleSourceError` with the message `Source  cannot be processed by Reek.` | A `StringIO` is not an `IO`, so `SourceCode#origin` is `nil`, and parsing fails. | `test_sources_of_each_kind_match_reek` |
| A file that cannot be read raises `IncomprehensibleSourceError`, but only when `smells` is called. | `SourceCode#code` reads lazily, inside `Examiner#wrap_exceptions`. | `test_unreadable_source_matches_reek` |
