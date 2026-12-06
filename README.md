# reek-rs

> [!WARNING]
> This is a vibe coded, pseudo port of the [Reek](https://github.com/troessner/reek) Ruby gem. Use at your own risk. When things go right, credit goes to the authors this code is based on. When things go wrong, blame goes to you for installing it.

## Credit

The code in `reek-rs` was generated from the work of Kevin Rutherford, Timo Roessner, Matijs van Zuijlen, Piotr Szotkowski and the other contributors to [Reek](https://github.com/troessner/reek). All credit for the design of the smell detectors this is based on goes to them.

See `THIRD_PARTY_NOTICES.md`, for all notices.

## Layout

```
crates/reek-core/   engine: Prism tree -> parser-gem tree -> contexts -> 29 detectors
crates/reek-cli/    reek-rs binary: JSON output for the parity harness
ext/reek_rs/        Ruby binding (Magnus, rb_sys)
lib/reek_rs.rb      ReekRs::Examiner, SmellWarning, Configuration::AppConfiguration, Errors
parity/             oracles, comparers, fixtures, configuration and table generators
test/               Ruby tests: ReekRs against ::Reek
```

## Installing

The Ruby gem builds the extension with Cargo, so you will need Rust 1.88 or later.

As a Ruby gem:

```sh
gem install reek_rs
```

As a Rust library or the `reek-rs` binary:

```sh
cargo add reek-core
cargo install reek-cli
```

## Building

Rust 1.88 or later (encoding_rs 0.8.44 requires it) and Ruby 3.2 or later.

```sh
bundle install
bundle exec rake compile     # builds lib/reek_rs/reek_rs.so
bundle exec rake test        # compares with the real reek gem
cargo test && cargo clippy --all-targets
cargo build --release -p reek-cli
```

If `bindgen` reports `'stdarg.h' file not found`, `libclang` cannot find its own headers. You'll need to point it at them, for example (use the path of your installed clang):

```bash
export BINDGEN_EXTRA_CLANG_ARGS="-I/usr/lib/clang/22/include"
```

Ruby 3.2's headers also need `-include stdbool.h` there with clang 22.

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

## Parity harness

```sh
cd parity && bundle install
./run.sh                       # fixtures (default)
./run.sh path/to/code ...      # any files or directories
REEK_CONFIG=configs/full.reek.yml ./run.sh path/to/code
./ast_run.sh path/to/code ...  # compares trees instead of smells
```

`run.sh` examines the files with both the original Reek gem (`oracle.rb`) and `reek-rs --smells`, then `compare.rb` diffs every smell and error. `ast_run.sh` does the same for the tree Reek builds (`ast_oracle.rb`, `ast_compare.rb`).

On parity:
- `parity/generate_single_byte_encodings.rb` rewrites Ruby's single-byte transcoding tables in `crates/reek-core/src/single_byte_encodings.rs`
- `parity/QUIRKS.md` lists behavior from Reek we're intentionally matching
- `DIVERGENCES.md` lists known differences

## License

MIT (see `LICENSE`). `reek-rs` ports code from Reek and other projects. Their notices are in `THIRD_PARTY_NOTICES.md`.
