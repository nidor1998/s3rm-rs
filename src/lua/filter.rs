//! Lua filter callback implementation.
//!
//! Adapted from s3sync's `callback/lua_filter_callback.rs`.
//! Converts `S3Object` to a Lua table and calls the Lua `filter()` function.

use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use tracing::error;

use crate::lua::engine::LuaScriptCallbackEngine;
use crate::types::S3Object;
use crate::types::filter_callback::FilterCallback;

/// Lua-based filter callback.
///
/// Loads a Lua script that defines a `filter(object)` function.
/// For each object, converts it to a Lua table and calls the function.
/// Returns `true` if the object should be deleted, `false` to skip it.
pub struct LuaFilterCallback {
    lua: LuaScriptCallbackEngine,
    callback_timeout: Duration,
}

impl LuaFilterCallback {
    /// Create a new Lua filter callback with the specified security mode.
    ///
    /// - `unsafe_lua`: Full capabilities (overrides other flags)
    /// - `allow_lua_os_library`: Enables OS library (when `unsafe_lua` is false)
    /// - Default: Safe mode (no OS/IO)
    /// - `callback_timeout_ms`: Timeout per callback invocation in milliseconds (0 = no timeout)
    #[allow(clippy::new_without_default)]
    pub fn new(
        memory_limit: usize,
        allow_lua_os_library: bool,
        unsafe_lua: bool,
        callback_timeout_ms: u64,
    ) -> Self {
        let lua = if unsafe_lua {
            LuaScriptCallbackEngine::unsafe_new(memory_limit)
        } else if allow_lua_os_library {
            LuaScriptCallbackEngine::new(memory_limit)
        } else {
            LuaScriptCallbackEngine::new_without_os_io_libs(memory_limit)
        };

        Self {
            lua,
            callback_timeout: Duration::from_millis(callback_timeout_ms),
        }
    }

    /// Load and compile a Lua filter script from a file path.
    pub fn load_and_compile(&mut self, script_path: &str) -> Result<()> {
        let lua_script = std::fs::read(script_path)?;
        self.lua.load_and_compile(&String::from_utf8(lua_script)?)
    }

    /// Load and compile a Lua filter script from a string.
    #[cfg(test)]
    pub fn load_and_compile_from_string(&mut self, script: &str) -> Result<()> {
        self.lua.load_and_compile(script)
    }

    async fn filter_by_lua(&mut self, object: &S3Object) -> Result<bool> {
        let table = self.lua.get_engine().create_table()?;
        table.set("key", object.key())?;
        table.set("last_modified", object.last_modified().to_string())?;
        table.set("version_id", object.version_id())?;
        table.set("e_tag", object.e_tag())?;
        // Note: is_latest() returns true for NotVersioning objects (they are
        // semantically the latest and only version) and defaults to true when the
        // field is absent (None) from the S3 response.
        table.set("is_latest", object.is_latest())?;
        table.set("is_delete_marker", object.is_delete_marker())?;
        table.set("size", object.size())?;

        let func: mlua::Function = self.lua.get_engine().globals().get("filter")?;

        if self.callback_timeout.is_zero() {
            let result: mlua::Value = func.call_async(table).await?;
            filter_decision(result)
        } else {
            let timeout_ms = self.callback_timeout.as_millis();
            let deadline = std::time::Instant::now() + self.callback_timeout;

            // Install a Lua hook that fires every 1000 instructions to check the deadline.
            // If hook installation fails, the timeout won't be enforced and the Lua
            // filter could hang the pipeline, so we propagate the error.
            self.lua
                .get_engine()
                .set_global_hook(
                    mlua::HookTriggers::new().every_nth_instruction(1000),
                    move |_lua, _debug| {
                        if std::time::Instant::now() >= deadline {
                            Err(mlua::Error::RuntimeError(format!(
                                "Lua filter callback timed out after {}ms",
                                timeout_ms
                            )))
                        } else {
                            Ok(mlua::VmState::Continue)
                        }
                    },
                )
                .map_err(|e| {
                    anyhow::anyhow!(
                        "Failed to install Lua timeout hook for filter callback: {}",
                        e
                    )
                })?;

            let result: mlua::Result<mlua::Value> = func.call_async(table).await;

            // Remove the hook after execution
            self.lua.get_engine().remove_global_hook();

            match result {
                Ok(v) => filter_decision(v),
                Err(e) => Err(e.into()),
            }
        }
    }
}

/// Convert the Lua `filter()` return value into a delete decision.
///
/// Lua treats every value except `nil` and `false` as truthy, so a script that
/// returns `0` or `"false"` to mean "keep" would otherwise delete the object.
/// Only a boolean is accepted as a decision. `nil` (e.g. a missing `return`)
/// keeps the object, which is the safe direction. Any other type is an error,
/// which stops the pipeline instead of guessing.
fn filter_decision(value: mlua::Value) -> Result<bool> {
    match value {
        mlua::Value::Boolean(decision) => Ok(decision),
        mlua::Value::Nil => Ok(false),
        other => Err(anyhow::anyhow!(
            "Lua filter() must return a boolean, but returned a {} value",
            other.type_name()
        )),
    }
}

#[async_trait]
impl FilterCallback for LuaFilterCallback {
    async fn filter(&mut self, object: &S3Object) -> Result<bool> {
        let result = self.filter_by_lua(object).await;
        if let Err(err) = &result {
            error!("Lua script filter callback error: {}", err);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_sdk_s3::primitives::DateTime;
    use aws_sdk_s3::types::{DeleteMarkerEntry, Object, ObjectVersion};

    fn make_test_object(key: &str) -> S3Object {
        S3Object::NotVersioning(
            Object::builder()
                .key(key)
                .size(1024)
                .last_modified(DateTime::from_secs(1000))
                .build(),
        )
    }

    #[tokio::test]
    async fn create_all_modes() {
        let _callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        let _callback = LuaFilterCallback::new(8 * 1024 * 1024, true, false, 0);
        let _callback = LuaFilterCallback::new(0, true, true, 0);
    }

    #[tokio::test]
    async fn filter_returns_true() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        callback
            .load_and_compile_from_string("function filter(obj) return true end")
            .unwrap();

        let object = make_test_object("test-key");
        let result = callback.filter(&object).await.unwrap();
        assert!(result);
    }

    #[tokio::test]
    async fn filter_returns_false() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        callback
            .load_and_compile_from_string("function filter(obj) return false end")
            .unwrap();

        let object = make_test_object("test-key");
        let result = callback.filter(&object).await.unwrap();
        assert!(!result);
    }

    // Lua truthiness must never turn a non-boolean return value into a deletion.
    #[tokio::test]
    async fn filter_non_boolean_return_is_error() {
        for callback_timeout_ms in [0, 5000] {
            for returned in ["0", "1", "\"false\"", "\"\"", "{}"] {
                let mut callback =
                    LuaFilterCallback::new(8 * 1024 * 1024, false, false, callback_timeout_ms);
                callback
                    .load_and_compile_from_string(&format!(
                        "function filter(obj) return {returned} end"
                    ))
                    .unwrap();

                let object = make_test_object("test-key");
                let result = callback.filter(&object).await;
                let err_msg = result
                    .expect_err(&format!("returning {returned} must be an error"))
                    .to_string();
                assert!(
                    err_msg.contains("must return a boolean"),
                    "unexpected error for {returned}: {err_msg}"
                );
            }
        }
    }

    #[tokio::test]
    async fn filter_nil_return_keeps_object() {
        for callback_timeout_ms in [0, 5000] {
            for script in [
                "function filter(obj) return nil end",
                "function filter(obj) end",
            ] {
                let mut callback =
                    LuaFilterCallback::new(8 * 1024 * 1024, false, false, callback_timeout_ms);
                callback.load_and_compile_from_string(script).unwrap();

                let object = make_test_object("test-key");
                assert!(!callback.filter(&object).await.unwrap());
            }
        }
    }

    #[tokio::test]
    async fn filter_accesses_object_key() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        callback
            .load_and_compile_from_string(
                r#"
                function filter(obj)
                    return obj.key == "include-me"
                end
                "#,
            )
            .unwrap();

        let include = make_test_object("include-me");
        assert!(callback.filter(&include).await.unwrap());

        let exclude = make_test_object("exclude-me");
        assert!(!callback.filter(&exclude).await.unwrap());
    }

    #[tokio::test]
    async fn filter_accesses_object_size() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        callback
            .load_and_compile_from_string(
                r#"
                function filter(obj)
                    return obj.size > 500
                end
                "#,
            )
            .unwrap();

        // Object with size 1024 should pass
        let object = make_test_object("big-file");
        assert!(callback.filter(&object).await.unwrap());
    }

    #[tokio::test]
    async fn filter_error_on_missing_function() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        callback
            .load_and_compile_from_string("-- no filter function defined")
            .unwrap();

        let object = make_test_object("test-key");
        let result = callback.filter(&object).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn filter_error_on_runtime_error() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 0);
        callback
            .load_and_compile_from_string(
                r#"
                function filter(obj)
                    error("intentional error")
                end
                "#,
            )
            .unwrap();

        let object = make_test_object("test-key");
        let result = callback.filter(&object).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn filter_timeout_returns_error() {
        // Use a short timeout (100ms) with an infinite loop script
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 100);
        callback
            .load_and_compile_from_string(
                r#"
                function filter(obj)
                    while true do end
                    return true
                end
                "#,
            )
            .unwrap();

        let object = make_test_object("test-key");
        let result = callback.filter(&object).await;
        assert!(result.is_err());
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("timed out"),
            "Expected timeout error, got: {}",
            err_msg
        );
    }

    #[tokio::test]
    async fn filter_with_timeout_normal_execution() {
        // Verify that a normal script completes within the timeout
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 5000);
        callback
            .load_and_compile_from_string("function filter(obj) return true end")
            .unwrap();

        let object = make_test_object("test-key");
        let result = callback.filter(&object).await.unwrap();
        assert!(result);
    }

    // With --delete-all-versions, delete markers reach the filter. A delete marker has
    // no content, so the fields it lacks must be nil or zero instead of an error.
    #[tokio::test]
    async fn filter_delete_marker() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 5000);
        callback
            .load_and_compile_from_string(
                r#"
                function filter(obj)
                    return obj.key == "dir21/deleted.dat"
                        and obj.version_id == "version1"
                        and obj.is_delete_marker == true
                        and obj.is_latest == true
                        and obj.e_tag == nil
                        and obj.size == 0
                        and type(obj.last_modified) == "string"
                end
                "#,
            )
            .unwrap();

        let delete_marker = S3Object::DeleteMarker(
            DeleteMarkerEntry::builder()
                .key("dir21/deleted.dat")
                .version_id("version1")
                .is_latest(true)
                .last_modified(DateTime::from_secs(1))
                .build(),
        );

        assert!(callback.filter(&delete_marker).await.unwrap());
    }

    #[tokio::test]
    async fn filter_delete_marker_without_optional_fields() {
        for callback_timeout_ms in [0, 5000] {
            let mut callback =
                LuaFilterCallback::new(8 * 1024 * 1024, false, false, callback_timeout_ms);
            callback
                .load_and_compile_from_string(
                    r#"
                    function filter(obj)
                        return obj.is_delete_marker and obj.version_id == nil and obj.e_tag == nil
                    end
                    "#,
                )
                .unwrap();

            // Only the fields S3 always returns are set: no version ID and no is_latest.
            let delete_marker = S3Object::DeleteMarker(
                DeleteMarkerEntry::builder()
                    .key("deleted.dat")
                    .last_modified(DateTime::from_secs(1))
                    .build(),
            );

            assert!(callback.filter(&delete_marker).await.unwrap());
        }
    }

    #[tokio::test]
    async fn filter_object_version() {
        let mut callback = LuaFilterCallback::new(8 * 1024 * 1024, false, false, 5000);
        callback
            .load_and_compile_from_string(
                r#"
                function filter(obj)
                    return obj.version_id == "version1"
                        and obj.is_delete_marker == false
                        and obj.is_latest == false
                        and obj.e_tag == "\"etag1\""
                        and obj.size == 6
                end
                "#,
            )
            .unwrap();

        let version = S3Object::Versioning(
            ObjectVersion::builder()
                .key("dir21/data.dat")
                .version_id("version1")
                .is_latest(false)
                .e_tag("\"etag1\"")
                .size(6)
                .last_modified(DateTime::from_secs(1))
                .build(),
        );

        assert!(callback.filter(&version).await.unwrap());
    }
}
