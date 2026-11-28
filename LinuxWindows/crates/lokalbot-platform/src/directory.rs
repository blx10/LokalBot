use std::collections::HashSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdPerson {
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distinguished_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_principal_name: Option<String>,
}

pub fn escape_ldap_filter(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str(r"\5c"),
            '*' => out.push_str(r"\2a"),
            '(' => out.push_str(r"\28"),
            ')' => out.push_str(r"\29"),
            '\0' => out.push_str(r"\00"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn build_ldap_filter(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.chars().count() < 3 {
        return None;
    }
    let escaped = escape_ldap_filter(trimmed);
    Some(format!(
        "(&(objectCategory=person)(objectClass=user)(displayName=*{escaped}*))"
    ))
}

pub fn parse_ad_search_json(raw: &str) -> Vec<AdPerson> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let items: Vec<AdPerson> = match serde_json::from_str::<Vec<AdPerson>>(trimmed) {
        Ok(list) => list,
        Err(_) => match serde_json::from_str::<AdPerson>(trimmed) {
            Ok(single) => vec![single],
            Err(_) => return Vec::new(),
        },
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for mut item in items {
        item.display_name = item.display_name.trim().to_string();
        if item.display_name.is_empty() {
            continue;
        }
        item.object_guid = item
            .object_guid
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        item.distinguished_name = item
            .distinguished_name
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        item.user_principal_name = item
            .user_principal_name
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let dedup_key = item
            .object_guid
            .clone()
            .unwrap_or_else(|| item.display_name.to_lowercase());
        if seen.insert(dedup_key) {
            out.push(item);
        }
    }
    out
}

#[cfg(windows)]
pub fn is_ad_joined() -> bool {
    std::env::var_os("USERDNSDOMAIN").is_some_and(|v| !v.is_empty())
}

#[cfg(not(windows))]
pub fn is_ad_joined() -> bool {
    false
}

pub fn format_ad_guid(bytes: &[u8]) -> Option<String> {
    if bytes.len() != 16 {
        return None;
    }
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    Some(format!(
        "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    ))
}

#[cfg(windows)]
mod win_ldap {
    use std::collections::HashSet;
    use std::ptr;

    use windows::Win32::Networking::Ldap::{
        LDAP, LDAP_AUTH_OTHERKIND, LDAP_BERVAL, LDAP_OPT_PROTOCOL_VERSION, LDAP_OPT_REFERRALS,
        LDAP_OPT_TIMELIMIT, LDAP_PORT, LDAP_SCOPE_BASE, LDAP_SCOPE_SUBTREE, LDAP_SIZELIMIT_EXCEEDED,
        LDAP_SUCCESS, LDAP_TIMEVAL, LDAP_VERSION3, LDAPMessage, ldap_bind_sW, ldap_first_entry,
        ldap_get_values_lenW, ldap_get_valuesW, ldap_initW, ldap_msgfree, ldap_next_entry,
        ldap_search_ext_sW, ldap_set_optionW, ldap_unbind_s, ldap_value_free_len, ldap_value_freeW,
    };
    use windows_core::{PCWSTR, PWSTR};

    use super::{AdPerson, format_ad_guid};

    const LDAP_AUTH_NEGOTIATE: u32 = (LDAP_AUTH_OTHERKIND as u32) | 0x0400;

    struct LdapHandle(*mut LDAP);

    impl Drop for LdapHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ldap_unbind_s(self.0);
                }
            }
        }
    }

    struct LdapMsg(*mut LDAPMessage);

    impl Drop for LdapMsg {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ldap_msgfree(self.0);
                }
            }
        }
    }

    struct LdapValues(*mut PWSTR);

    impl Drop for LdapValues {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ldap_value_freeW(Some(self.0 as *const PCWSTR));
                }
            }
        }
    }

    struct LdapBerValues(*mut *mut LDAP_BERVAL);

    impl Drop for LdapBerValues {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ldap_value_free_len(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn first_string_attr(
        ld: *mut LDAP,
        entry: *mut LDAPMessage,
        attr_wide: &[u16],
    ) -> Option<String> {
        let vals = unsafe { ldap_get_valuesW(ld, entry, PCWSTR::from_raw(attr_wide.as_ptr())) };
        if vals.is_null() {
            return None;
        }
        let _guard = LdapValues(vals);
        let first = unsafe { *vals };
        if first.is_null() {
            return None;
        }
        let s = unsafe { first.to_string() }.ok()?;
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    unsafe fn first_guid_attr(
        ld: *mut LDAP,
        entry: *mut LDAPMessage,
        attr_wide: &[u16],
    ) -> Option<String> {
        let vals =
            unsafe { ldap_get_values_lenW(ld, entry, PCWSTR::from_raw(attr_wide.as_ptr())) };
        if vals.is_null() {
            return None;
        }
        let _guard = LdapBerValues(vals);
        let first = unsafe { *vals };
        if first.is_null() {
            return None;
        }
        let bv = unsafe { &*first };
        if bv.bv_val.is_null() || bv.bv_len == 0 {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(bv.bv_val.0, bv.bv_len as usize) };
        format_ad_guid(bytes)
    }

    pub fn search_ad_people(filter: &str, limit: usize) -> Vec<AdPerson> {
        let ld_raw = unsafe { ldap_initW(PCWSTR::null(), LDAP_PORT) };
        if ld_raw.is_null() {
            return Vec::new();
        }
        let ld = LdapHandle(ld_raw);

        let version = LDAP_VERSION3;
        if unsafe {
            ldap_set_optionW(
                ld.0,
                LDAP_OPT_PROTOCOL_VERSION as i32,
                (&version as *const u32).cast(),
            )
        } != LDAP_SUCCESS.0 as u32
        {
            return Vec::new();
        }

        if unsafe { ldap_set_optionW(ld.0, LDAP_OPT_REFERRALS as i32, ptr::null()) }
            != LDAP_SUCCESS.0 as u32
        {
            return Vec::new();
        }

        let timelimit = 5u32;
        if unsafe {
            ldap_set_optionW(
                ld.0,
                LDAP_OPT_TIMELIMIT as i32,
                (&timelimit as *const u32).cast(),
            )
        } != LDAP_SUCCESS.0 as u32
        {
            return Vec::new();
        }

        if unsafe { ldap_bind_sW(ld.0, PCWSTR::null(), PCWSTR::null(), LDAP_AUTH_NEGOTIATE) }
            != LDAP_SUCCESS.0 as u32
        {
            return Vec::new();
        }

        let empty_base = to_wide("");
        let root_filter = to_wide("(objectClass=*)");
        let attr_default_nc = to_wide("defaultNamingContext");
        let root_attrs = [attr_default_nc.as_ptr(), ptr::null()];
        let mut root_timeout = LDAP_TIMEVAL {
            tv_sec: 5,
            tv_usec: 0,
        };
        let mut root_res_raw: *mut LDAPMessage = ptr::null_mut();
        let root_rc = unsafe {
            ldap_search_ext_sW(
                ld.0,
                PCWSTR::from_raw(empty_base.as_ptr()),
                LDAP_SCOPE_BASE,
                PCWSTR::from_raw(root_filter.as_ptr()),
                root_attrs.as_ptr(),
                0,
                None,
                None,
                &mut root_timeout,
                1,
                &mut root_res_raw,
            )
        };
        let root_res = LdapMsg(root_res_raw);
        if root_rc != LDAP_SUCCESS.0 as u32 || root_res.0.is_null() {
            return Vec::new();
        }
        let root_entry = unsafe { ldap_first_entry(ld.0, root_res.0) };
        if root_entry.is_null() {
            return Vec::new();
        }
        let Some(base_dn) = (unsafe { first_string_attr(ld.0, root_entry, &attr_default_nc) })
        else {
            return Vec::new();
        };

        let base_wide = to_wide(&base_dn);
        let filter_wide = to_wide(filter);
        let attr_display_name = to_wide("displayName");
        let attr_object_guid = to_wide("objectGUID");
        let attr_distinguished_name = to_wide("distinguishedName");
        let attr_upn = to_wide("userPrincipalName");
        let attrs = [
            attr_display_name.as_ptr(),
            attr_object_guid.as_ptr(),
            attr_distinguished_name.as_ptr(),
            attr_upn.as_ptr(),
            ptr::null(),
        ];
        let mut search_timeout = LDAP_TIMEVAL {
            tv_sec: 5,
            tv_usec: 0,
        };
        let sizelimit = limit.min(25) as u32;
        let mut res_raw: *mut LDAPMessage = ptr::null_mut();
        let rc = unsafe {
            ldap_search_ext_sW(
                ld.0,
                PCWSTR::from_raw(base_wide.as_ptr()),
                LDAP_SCOPE_SUBTREE,
                PCWSTR::from_raw(filter_wide.as_ptr()),
                attrs.as_ptr(),
                0,
                None,
                None,
                &mut search_timeout,
                sizelimit,
                &mut res_raw,
            )
        };
        let res = LdapMsg(res_raw);
        if (rc != LDAP_SUCCESS.0 as u32 && rc != LDAP_SIZELIMIT_EXCEEDED.0 as u32)
            || res.0.is_null()
        {
            return Vec::new();
        }

        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut entry = unsafe { ldap_first_entry(ld.0, res.0) };
        while !entry.is_null() {
            if let Some(display_name) =
                unsafe { first_string_attr(ld.0, entry, &attr_display_name) }
            {
                let object_guid = unsafe { first_guid_attr(ld.0, entry, &attr_object_guid) };
                let distinguished_name =
                    unsafe { first_string_attr(ld.0, entry, &attr_distinguished_name) };
                let user_principal_name = unsafe { first_string_attr(ld.0, entry, &attr_upn) };
                let dedup_key = object_guid
                    .clone()
                    .unwrap_or_else(|| display_name.to_lowercase());
                if seen.insert(dedup_key) {
                    out.push(AdPerson {
                        display_name,
                        object_guid,
                        distinguished_name,
                        user_principal_name,
                    });
                    if out.len() >= limit {
                        break;
                    }
                }
            }
            entry = unsafe { ldap_next_entry(ld.0, entry) };
        }
        out
    }
}

#[cfg(windows)]
pub fn search_ad_people(query: &str, limit: usize) -> Vec<AdPerson> {
    let Some(filter) = build_ldap_filter(query) else {
        return Vec::new();
    };
    if !is_ad_joined() || limit == 0 {
        return Vec::new();
    }
    win_ldap::search_ad_people(&filter, limit.min(25))
}

#[cfg(not(windows))]
pub fn search_ad_people(_query: &str, _limit: usize) -> Vec<AdPerson> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ldap_filter_escapes_special_characters() {
        assert_eq!(escape_ldap_filter(r"A*(B)\C"), r"A\2a\28B\29\5cC");
    }

    #[test]
    fn ldap_filter_preserves_turkish_utf8_characters() {
        assert_eq!(
            escape_ldap_filter("Çağıl Şahin (Özgür)*"),
            r"Çağıl Şahin \28Özgür\29\2a"
        );
        assert_eq!(
            build_ldap_filter("  İsmail Ünal  "),
            Some("(&(objectCategory=person)(objectClass=user)(displayName=*İsmail Ünal*))".into())
        );
    }

    #[test]
    fn format_ad_guid_handles_mixed_endian_and_invalid_lengths() {
        let bytes: [u8; 16] = [
            0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff,
        ];
        assert_eq!(
            format_ad_guid(&bytes).as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(format_ad_guid(&[]), None);
        assert_eq!(format_ad_guid(&bytes[..15]), None);
        assert_eq!(format_ad_guid(&[0u8; 17]), None);
    }

    #[test]
    fn build_ldap_filter_requires_three_characters() {
        assert_eq!(build_ldap_filter(""), None);
        assert_eq!(build_ldap_filter("  al "), None);
        assert_eq!(
            build_ldap_filter(" alp "),
            Some("(&(objectCategory=person)(objectClass=user)(displayName=*alp*))".into())
        );
    }

    #[test]
    fn parse_ad_search_json_handles_array_single_and_empty() {
        let array = r#"[{"displayName":"Ayse Yilmaz","objectGuid":"1122","distinguishedName":"CN=Ayse","userPrincipalName":"ayse@corp.local"},{"displayName":"  ","objectGuid":"9999"}]"#;
        let parsed = parse_ad_search_json(array);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].display_name, "Ayse Yilmaz");
        assert_eq!(parsed[0].object_guid.as_deref(), Some("1122"));
        assert_eq!(
            parsed[0].user_principal_name.as_deref(),
            Some("ayse@corp.local")
        );

        let single = r#"{"displayName":"Jane Doe","objectGuid":"abcd","distinguishedName":null,"userPrincipalName":"jane.doe@example.local"}"#;
        let parsed_single = parse_ad_search_json(single);
        assert_eq!(parsed_single.len(), 1);
        assert_eq!(parsed_single[0].display_name, "Jane Doe");

        assert!(parse_ad_search_json("").is_empty());
        assert!(parse_ad_search_json("not json").is_empty());
    }
}
