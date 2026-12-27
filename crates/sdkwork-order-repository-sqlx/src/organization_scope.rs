/// Resolves the concrete non-null organization scope used by SQL predicates.
///
/// A missing or blank scope maps to the tenant-global sentinel `"0"` only at
/// this repository boundary, after the verified request/login scope has already
/// been resolved. SQL binds this concrete string and compares
/// `organization_id = CAST($n AS TEXT)`; it never uses an optional `$n IS NULL`
/// widening branch (`PAYMENT_SCOPE_SPEC.md` §1/§5, `DATABASE_SPEC.md` §16).
pub(crate) fn concrete_organization_scope<'a>(organization_id: Option<&'a str>) -> &'a str {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("0")
}

#[cfg(test)]
mod tests {
    use super::concrete_organization_scope;

    #[test]
    fn concrete_organization_scope_normalizes_missing_and_blank_values() {
        assert_eq!(concrete_organization_scope(None), "0");
        assert_eq!(concrete_organization_scope(Some("")), "0");
        assert_eq!(concrete_organization_scope(Some("   ")), "0");
        assert_eq!(concrete_organization_scope(Some(" 42 ")), "42");
        assert_eq!(concrete_organization_scope(Some("0")), "0");
    }
}
