# frozen_string_literal: true

require "bundler/gem_tasks"
require "rake/testtask"
require "rb_sys/extensiontask"

GEMSPEC = Gem::Specification.load("reek_rs.gemspec")

RbSys::ExtensionTask.new("reek_rs", GEMSPEC) do |ext|
  ext.lib_dir = "lib/reek_rs"
end

Rake::TestTask.new(:test) do |t|
  t.libs << "test"
  t.test_files = FileList["test/**/test_*.rb"]
end

task test: :compile
task default: :test
