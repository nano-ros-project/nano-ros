//! The ROS root namespace has ONE spelling across the RMW seam: `/`.
//!
//! An entity that states no namespace arrives as `""`, and a node the
//! executor announces in the root arrives as `/`. They are the same node, so
//! every table that keys or compares on a namespace asks this helper first.

// Issue 2947: the C-ABI shim's node table kept `("talker", "")` and
// `("talker", "/")` apart, so a one-node image refused the node's `/rosout`
// writer. The normalisation had been spelled by hand at a dozen sites, and
// the one that lacked it was the one that broke.

/// The root namespace, in the one spelling every table stores.
pub const ROOT_NAMESPACE: &str = "/";

/// `namespace` in the spelling every table stores: `""` becomes
/// [`ROOT_NAMESPACE`], anything else is returned unchanged.
#[inline]
pub const fn canonical_namespace(namespace: &str) -> &str {
    if namespace.is_empty() {
        ROOT_NAMESPACE
    } else {
        namespace
    }
}

/// Do `a` and `b` name the same namespace? `""` and `/` are both the root,
/// and a relative spelling (`robot`) names the absolute one (`/robot`), as
/// rcl makes it absolute.
#[inline]
pub fn same_namespace(a: &str, b: &str) -> bool {
    a.strip_prefix('/').unwrap_or(a) == b.strip_prefix('/').unwrap_or(b)
}

// GitHub #8161.
/// `namespace` in rcl's stored form, the one every getter answers and every
/// graph announcement carries: `""` is the root `/`, and a relative namespace
/// gains its leading `/` (`robot` -> `/robot`), as `rcl_node_init` does. An
/// absolute namespace is unchanged. `None` when the result does not fit `N`.
///
/// Every place a node's namespace is STORED calls this once, at init; the
/// comparisons go through [`same_namespace`], which already reads both
/// spellings as one.
pub fn absolute_namespace<const N: usize>(namespace: &str) -> Option<heapless::String<N>> {
    let mut out = heapless::String::<N>::new();
    if !namespace.starts_with('/') {
        out.push('/').ok()?;
    }
    out.push_str(namespace).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_has_one_spelling() {
        assert_eq!(canonical_namespace(""), "/");
        assert_eq!(canonical_namespace("/"), "/");
        assert_eq!(canonical_namespace("/robot"), "/robot");
        assert!(same_namespace("", "/"));
        assert!(!same_namespace("", "/robot"));
    }

    #[test]
    fn a_relative_namespace_is_stored_absolute() {
        let abs = |ns: &str| absolute_namespace::<16>(ns).expect("fits");
        assert_eq!(abs(""), "/");
        assert_eq!(abs("/"), "/");
        assert_eq!(abs("rclc"), "/rclc");
        assert_eq!(abs("/rclc"), "/rclc");
        assert_eq!(abs("a/b"), "/a/b");
        assert!(
            absolute_namespace::<4>("abcd").is_none(),
            "the slash needs a byte too"
        );
        assert!(same_namespace("rclc", "/rclc"));
        assert!(!same_namespace("rclc", "/rcl"));
    }
}
