# reek_rs

Reek 6.5.0's code smells, computed in Rust from Prism's syntax tree. For any
Ruby file, `reek_rs` returns the same smells (smell type, context, lines,
message, source and parameters, in the same order) as Reek 6.5.0, or raises
the same `Reek::Errors` class with the same message. `.reek.yml` files and
`:reek:` source comments are read as Reek reads them, errors included.

## Credit

The code in `reek_rs` was generated from the work of Reek's authors:
[Reek](https://github.com/troessner/reek) 6.5.0, the Ruby gem by Kevin
Rutherford, Timo Roessner, Matijs van Zuijlen, Piotr Szotkowski and its
contributors, whose smell detectors, messages and configuration it
reproduces. All credit for the design of those detectors goes to them.

`reek_rs` ports code from these projects, whose copyright holders keep
their rights under each project's license:

| Project | Copyright | License |
| --- | --- | --- |
| [Reek](https://github.com/troessner/reek) | Kevin Rutherford | MIT |
| [Prism](https://github.com/ruby/prism) (`Prism::Translation::Parser`) | Ruby developers | MIT |
| [parser](https://github.com/whitequark/parser) (comment association) | parser project contributors; Catherine (whitequark) | MIT |
| [Ruby](https://github.com/ruby/ruby) (single-byte encoding tables) | Yukihiro Matsumoto | BSD-2-Clause |

The full notices are in `THIRD_PARTY_NOTICES.md`.

## Layout

```
crates/reek-core/   engine: Prism tree -> parser-gem tree -> contexts -> 29 detectors
crates/reek-cli/    reek-rs binary: JSON output for the parity harness
ext/reek_rs/        Ruby binding (Magnus, rb_sys)
lib/reek_rs.rb      ReekRs::Examiner, SmellWarning, Configuration::AppConfiguration, Errors
parity/             oracles, comparers, fixtures, configuration and table generators
test/               Ruby tests: ReekRs against ::Reek
```

`reek-core` follows Reek's pipeline. `translate` turns Prism's tree into the
tree the parser gem builds (a port of `Prism::Translation::Parser`), with
parser-gem comment association. `context` ports `ContextBuilder`, and
`detectors/` has one file per smell detector. `config` ports
`AppConfiguration`, its file finder, schema validation and directory
directives, and `code_comment` ports `CodeComment`. `yaml` loads YAML as
Psych's `safe_load` does.

## Installing

As a Ruby gem (builds the extension with Cargo, so it needs Rust 1.85 or
later):

```sh
gem install reek_rs
```

As a Rust library or the `reek-rs` binary:

```sh
cargo add reek-core
cargo install reek-cli
```

## Building

Rust 1.85 or later (magnus 0.9 requires it) and Ruby 3.1 or later.

```sh
bundle install
bundle exec rake compile     # builds lib/reek_rs/reek_rs.so
bundle exec rake test        # compares with the real reek gem
cargo test && cargo clippy --all-targets
cargo build --release -p reek-cli
```

If bindgen reports `'stdarg.h' file not found`, libclang cannot find its own
headers; point it at them, for example
`BINDGEN_EXTRA_CLANG_ARGS="-I/usr/lib/clang/22/include"`.

## Ruby API

The parts of Reek's API that RubyCritic uses, under `ReekRs` instead of
`Reek`:

```ruby
require "reek_rs"

configuration = ReekRs::Configuration::AppConfiguration.from_default_path
configuration = ReekRs::Configuration::AppConfiguration.from_path(Pathname(".reek.yml"))
configuration = ReekRs::Configuration::AppConfiguration.default
configuration.path_excluded?(Pathname("lib/foo.rb"))

examiner = ReekRs::Examiner.new(Pathname("lib/foo.rb"),   # or a File, IO or String of code
                                configuration: configuration,
                                filter_by_smells: ["FeatureEnvy"],
                                error_handler: handler)    # #handle(error) -> true to continue
examiner.smells          # [ReekRs::SmellWarning, ...]
examiner.smells_count
examiner.smelly?
examiner.origin

smell = examiner.smells.first
smell.smell_type         # "FeatureEnvy"
smell.context            # "Foo#bar"
smell.lines              # [12, 14]
smell.message
smell.source             # "lib/foo.rb"
smell.parameters         # { name: "other" }
smell.to_hash / smell.yaml_hash / smell.base_message / smell.explanatory_link

ReekRs.examine_files(paths, configuration:, filter_by_smells: [])
# { path => [SmellWarning, ...] or the error Reek would raise }, examined in parallel
ReekRs::REEK_COMPAT      # "6.5.0"
```

Errors are `ReekRs::Errors::*`, named like `Reek::Errors::*` (`SyntaxError`,
`EncodingError`, `IncomprehensibleSourceError`, `ConfigFileError`, and the
four comment errors). An invalid regexp in a configuration file raises
`RegexpError`, as in Reek.

## CLI

```sh
reek-rs --smells [--config FILE] PATHS...   # one JSON line per file
reek-rs --dump-ast PATHS...                 # the parser-gem tree Reek examines
```

Without `--config`, the configuration file is found as Reek finds it: the
first `.reek.yml` in the current directory or a directory above it, else in
the home directory.

## Parity harness

```sh
cd parity && bundle install
./run.sh                       # fixtures (default)
./run.sh path/to/code ...      # any files or directories
REEK_CONFIG=configs/full.reek.yml ./run.sh path/to/code
./ast_run.sh path/to/code ...  # compares trees instead of smells
```

`run.sh` examines the files with real Reek (`oracle.rb`, pinned to reek 6.5.0
and parser 3.3.14.0) and with `reek-rs --smells`, then `compare.rb` diffs
every smell and error. `ast_run.sh` does the same for the tree Reek builds
(`ast_oracle.rb`, `ast_compare.rb`), reporting the first node that differs.

`ruby generate_single_byte_encodings.rb` rewrites Ruby's single-byte
transcoding tables in `crates/reek-core/src/single_byte_encodings.rs`.
`QUIRKS.md` lists Reek behavior matched on purpose; `../DIVERGENCES.md` lists
the known differences.

Checked so far: every `.rb` file in the installed gems of a Ruby 3.3 setup
(20,481 files) except 39 generated parsers over 200 KB, on which Reek takes
more than 15 minutes each; plus Reek's own source with
`parity/configs/full.reek.yml`. Smells and trees also match on the fixtures,
the syntax probes and the standard library under Ruby 3.2.10 (907 files),
3.4.13 (981 files) and 4.0.10 (727 files).

## License

MIT (see `LICENSE`). `reek_rs` ports code from Reek and other projects;
their notices are in `THIRD_PARTY_NOTICES.md`.
