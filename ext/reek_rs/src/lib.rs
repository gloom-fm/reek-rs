//! Ruby binding for reek-core. `lib/reek_rs.rb` builds Reek's public API
//! (`Examiner`, `SmellWarning`, `Configuration::AppConfiguration`) on top of
//! `ReekRs::Native`.

use std::path::Path;

use magnus::{function, method, prelude::*, Error, RArray, RString, Ruby, Value};
use rayon::prelude::*;
use reek_core::config::{AppConfiguration, ConfigError};
use reek_core::detectors::{Parameter, SmellWarning};
use reek_core::examiner::{examine, examine_file, ExaminerError};

/// `ReekRs::Native::Configuration`: a loaded configuration.
#[magnus::wrap(class = "ReekRs::Native::Configuration", free_immediately, size)]
struct NativeConfiguration(AppConfiguration);

/// A configuration, or the error loading it: `[configuration, nil, nil]` or
/// `[nil, error_class, message]`.
fn configuration_result(ruby: &Ruby, result: Result<AppConfiguration, ConfigError>) -> Result<RArray, Error> {
    let array = ruby.ary_new_capa(3);
    match result {
        Ok(configuration) => {
            array.push(NativeConfiguration(configuration))?;
            array.push(ruby.qnil())?;
            array.push(ruby.qnil())?;
        }
        Err(error) => {
            array.push(ruby.qnil())?;
            array.push(error.class)?;
            array.push(error.message)?;
        }
    }
    Ok(array)
}

/// `Native::Configuration.from_default_path`.
fn configuration_from_default_path(ruby: &Ruby) -> Result<RArray, Error> {
    configuration_result(ruby, AppConfiguration::from_default_path())
}

/// `Native::Configuration.from_path(path)`.
fn configuration_from_path(ruby: &Ruby, path: String) -> Result<RArray, Error> {
    configuration_result(ruby, AppConfiguration::from_path(Path::new(&path)))
}

/// `Native::Configuration.default`.
fn configuration_default() -> NativeConfiguration {
    NativeConfiguration(AppConfiguration::default())
}

impl NativeConfiguration {
    /// `#exclude_paths`: the patterns, as written.
    fn exclude_paths(&self) -> Vec<String> {
        self.0.exclude_paths().to_vec()
    }

    /// `#directive_error(origin)`: `nil`, or `[error_class, message]` when
    /// choosing the directive for the file fails.
    fn directive_error(&self, origin: String) -> Option<(String, String)> {
        self.0.directive_for(&origin).err().map(|error| (error.class.to_string(), error.message))
    }
}

/// One file's result: `[:smells, [smell, ...]]` or `[:error, error_class,
/// message, cause]`, where a smell is `[smell_type, context, lines, message,
/// source, [[parameter, value], ...]]`.
fn result_to_ruby(ruby: &Ruby, result: Result<Vec<SmellWarning>, ExaminerError>) -> Result<RArray, Error> {
    let array = ruby.ary_new_capa(4);
    match result {
        Ok(smells) => {
            array.push(ruby.to_symbol("smells"))?;
            let list = ruby.ary_new_capa(smells.len());
            for smell in &smells {
                list.push(smell_to_ruby(ruby, smell)?)?;
            }
            array.push(list)?;
        }
        Err(error) => {
            array.push(ruby.to_symbol("error"))?;
            array.push(error.class)?;
            array.push(error.message)?;
            array.push(error.cause)?;
        }
    }
    Ok(array)
}

fn smell_to_ruby(ruby: &Ruby, smell: &SmellWarning) -> Result<RArray, Error> {
    let parameters = ruby.ary_new_capa(smell.parameters.len());
    for (key, value) in &smell.parameters {
        let value: Value = match value {
            Parameter::String(text) => ruby.str_new(text).as_value(),
            Parameter::Integer(number) => ruby.integer_from_i64(*number).as_value(),
            Parameter::Strings(texts) => ruby.ary_from_vec(texts.clone()).as_value(),
        };
        parameters.push((ruby.to_symbol(key), value))?;
    }
    let array = ruby.ary_new_capa(6);
    array.push(smell.smell_type)?;
    array.push(smell.context.as_str())?;
    array.push(ruby.ary_from_vec(smell.lines.clone()))?;
    array.push(smell.message.as_str())?;
    array.push(smell.source.as_str())?;
    array.push(parameters)?;
    Ok(array)
}

/// `Native.examine(source, origin, configuration, filter_by_smells)`.
fn native_examine(
    ruby: &Ruby,
    source: RString,
    origin: String,
    configuration: &NativeConfiguration,
    filter_by_smells: Vec<String>,
) -> Result<RArray, Error> {
    // SAFETY: the bytes are copied before any Ruby code can run.
    let bytes = unsafe { source.as_slice() }.to_vec();
    let result = configuration.0.directive_for(&origin).map_err(ExaminerError::from_config).and_then(|directive| {
        examine(&bytes, &origin, &directive, &filter_by_smells).map_err(|error| ExaminerError::from_examine(error, &origin))
    });
    result_to_ruby(ruby, result)
}

/// `Native.examine_files(paths, configuration, filter_by_smells)`: reads and
/// examines the files in parallel; results come back in input order.
fn native_examine_files(
    ruby: &Ruby,
    paths: Vec<String>,
    configuration: &NativeConfiguration,
    filter_by_smells: Vec<String>,
) -> Result<RArray, Error> {
    let results: Vec<_> =
        paths.par_iter().map(|path| examine_file(path, &configuration.0, &filter_by_smells)).collect();
    let array = ruby.ary_new_capa(results.len());
    for result in results {
        array.push(result_to_ruby(ruby, result)?)?;
    }
    Ok(array)
}

#[magnus::init]
fn init(ruby: &Ruby) -> Result<(), Error> {
    let reek_rs = ruby.define_module("ReekRs")?;
    let native = reek_rs.define_module("Native")?;
    native.define_singleton_method("examine", function!(native_examine, 4))?;
    native.define_singleton_method("examine_files", function!(native_examine_files, 3))?;
    native.const_set("REEK_COMPAT", reek_core::REEK_COMPAT)?;
    let configuration = native.define_class("Configuration", ruby.class_object())?;
    configuration.define_singleton_method("from_default_path", function!(configuration_from_default_path, 0))?;
    configuration.define_singleton_method("from_path", function!(configuration_from_path, 1))?;
    configuration.define_singleton_method("default", function!(configuration_default, 0))?;
    configuration.define_method("exclude_paths", method!(NativeConfiguration::exclude_paths, 0))?;
    configuration.define_method("directive_error", method!(NativeConfiguration::directive_error, 1))?;
    Ok(())
}
