require_relative "lib/reek_rs/version"

Gem::Specification.new do |spec|
  spec.name = "reek-rs"
  spec.version = ReekRs::VERSION
  spec.summary = "Reek #{ReekRs::REEK_COMPAT} code smells, computed in Rust from Prism's syntax tree"
  spec.description = <<~TEXT
    ReekRs reproduces Reek #{ReekRs::REEK_COMPAT}'s smells (type, context, lines, message,
    source and parameters), configuration files and comment directives, without the
    parser gem.
  TEXT
  spec.authors = ["Eric Burns"]
  spec.homepage = "https://gloom.fm"
  spec.license = "MIT"
  spec.required_ruby_version = ">= 3.3"

  spec.files = Dir[
    "lib/**/*.rb",
    "ext/reek_rs/**/*.{rb,rs,toml}",
    "crates/reek-core/**/*.{rs,toml}",
    "crates/reek-cli/**/*.{rs,toml}",
    "Cargo.toml", "Cargo.lock",
    "README.md", "DIVERGENCES.md", "LICENSE", "THIRD_PARTY_NOTICES.md"
  ]
  spec.require_paths = ["lib"]
  spec.extensions = ["ext/reek_rs/extconf.rb"]

  spec.metadata["source_code_uri"] = "https://github.com/gloom-fm/reek-rs"
  spec.metadata["bug_tracker_uri"] = "https://github.com/gloom-fm/reek-rs/issues"
  spec.metadata["rubygems_mfa_required"] = "true"

  spec.add_dependency "rb_sys", "~> 0.9.130"
end
