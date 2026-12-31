//! The optimisation level of a C compile in a build script (GitHub #7696).
//!
//! Every `cc::Build` site states its own level (`-O2` for a kernel, `-Os` for
//! an embedded zenoh-pico), and a stated level overrides the one cc-rs would
//! read from cargo's `OPT_LEVEL`. So an image built at the size profile
//! (`nros-minsizerel`, `opt-level = "s"`) shrank its Rust while the C its build
//! scripts compiled kept whatever level the site wrote: zenoh-pico's shim, the
//! kernels and the boards' C did not shrink.
//!
//! The rule, in one place: when cargo's profile asks for SIZE (`OPT_LEVEL` is
//! `s` or `z`), every C compile takes that level; otherwise the site's stated
//! level stands, so the default and performance profiles build exactly as
//! before.

/// Set `build`'s optimisation level: cargo's size level when the profile asks
/// for one, else `stated` (`"2"`, `"s"`, ...).
pub fn set_opt_level(build: &mut cc::Build, stated: &str) {
    let profile = std::env::var("OPT_LEVEL").ok();
    build.opt_level_str(&choose(profile.as_deref(), stated));
}

/// [`set_opt_level`] for a `cc::Build` method chain:
/// `build.file(..).nros_opt_level("2").warnings(false)`.
pub trait NrosOptLevel {
    /// See [`set_opt_level`].
    fn nros_opt_level(&mut self, stated: &str) -> &mut Self;
}

impl NrosOptLevel for cc::Build {
    fn nros_opt_level(&mut self, stated: &str) -> &mut Self {
        set_opt_level(self, stated);
        self
    }
}

/// [`set_opt_level`]'s decision, without the environment.
pub fn choose(profile_opt_level: Option<&str>, stated: &str) -> String {
    match profile_opt_level {
        Some(size @ ("s" | "z")) => size.to_string(),
        _ => stated.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::choose;

    #[test]
    fn a_size_profile_sets_every_c_compile_to_its_size_level() {
        assert_eq!(choose(Some("s"), "2"), "s");
        assert_eq!(choose(Some("z"), "2"), "z");
        assert_eq!(choose(Some("z"), "s"), "z");
    }

    #[test]
    fn any_other_profile_keeps_the_level_the_site_states() {
        assert_eq!(choose(Some("2"), "s"), "s");
        assert_eq!(choose(Some("3"), "2"), "2");
        assert_eq!(choose(Some("0"), "2"), "2");
        assert_eq!(choose(None, "2"), "2");
    }
}
