# Known differences from Reek 6.5.0

Each item below was reproduced against Reek 6.5.0 (parser 3.3.14.0, Ruby
3.3). Each needs the owner's sign-off before release.

| Difference | Reek 6.5.0 | ReekRs | Status |
| --- | --- | --- | --- |
| Identifiers that start with a non-ASCII uppercase letter (`Été`) | The parser gem's lexer starts constants only with `A`-`Z`, so `Été` is a method call or local variable, and `class Été; end` is a `SyntaxError`. | Prism reads `Été` as a constant, as Ruby does: `class Été; end` is examined, and `Été = 1` inside a method is a `SyntaxError` ("dynamic constant assignment"). | Awaiting sign-off |
| `/\u00e9/n` (a `\u` escape in a regexp with the `n` flag) | The parser gem accepts it. | `SyntaxError`, as Ruby and Prism reject it. | Awaiting sign-off |
| `/\u00e9\C-d\M-a/n` (`\u` mixed with meta escapes in an `n` regexp) | `EncodingError` | `SyntaxError` | Awaiting sign-off |
| `:reek:String`, `:reek:Object` or another top-level constant that is not a detector, in a source comment | `SmellDetectors.const_get` finds the constant, and calling `configuration_keys` on it raises `NoMethodError`, reported as `IncomprehensibleSourceError`. Which names do this depends on the constants loaded in the process. | `BadDetectorInCommentError`, as for any other name that is not a detector. | Awaiting sign-off |
| Multibyte magic-comment encodings (Shift_JIS, Windows-31J, EUC-JP, GBK, GB18030, Big5, EUC-KR) | Ruby's transcoding tables. | The WHATWG Encoding Standard's tables (encoding_rs). Where they map a byte sequence differently, names and messages differ, or one side raises `EncodingError` and the other does not. Single-byte encodings use Ruby's own tables and match. | Awaiting sign-off |
| Other multibyte magic-comment encodings (CP949, Big5-HKSCS, EUC-TW, GB2312, eucJP-ms, CP51932, and so on) | Transcoded to UTF-8 and examined. | `IncomprehensibleSourceError`, whose cause names the encoding. | Awaiting sign-off |
| Message of a `ConfigFileError` for a `.reek.yml` that is not valid YAML | Ends with libyaml's description, e.g. `did not find expected node content while parsing a flow node at line 2 column 1`. | Same class and message prefix; the description is yaml-rust2's, e.g. `while parsing a node, did not find expected node content at byte 13 line 2 column 1`. | Awaiting sign-off |
| `long_message` of `SyntaxError`, `EncodingError` and `IncomprehensibleSourceError` raised from Rust | The cause is the parser gem's or Ruby's exception, with its backtrace. | The cause is a `RuntimeError` without a backtrace, holding Prism's first error message (`SyntaxError`), the reason (`IncomprehensibleSourceError`), or nothing (`EncodingError`, whose `long_message` shows `nil`). Errors raised while reading the source in Ruby keep the original exception. | Awaiting sign-off |
