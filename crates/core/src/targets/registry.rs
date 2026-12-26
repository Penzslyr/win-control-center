use crate::model::{Hive, RegData, State, Value, View};
use crate::{Error, Result};
use std::io::ErrorKind::NotFound;
use winreg::enums::*;
use winreg::types::{FromRegValue, ToRegValue};
use winreg::{RegKey, RegValue};

fn root(hive: Hive) -> RegKey {
    RegKey::predef(match hive {
        Hive::HKLM => HKEY_LOCAL_MACHINE,
        Hive::HKCU => HKEY_CURRENT_USER,
    })
}

fn flags(view: View) -> u32 {
    match view {
        View::Bit64 => KEY_WOW64_64KEY,
        View::Bit32 => KEY_WOW64_32KEY,
    }
}

fn label(hive: Hive, key: &str) -> String {
    format!("{hive:?}\\{key}")
}

/// Opens a key, or returns `None` if it does not exist.
fn open(hive: Hive, view: View, key: &str, access: u32) -> Result<Option<RegKey>> {
    match root(hive).open_subkey_with_flags(key, access | flags(view)) {
        Ok(k) => Ok(Some(k)),
        Err(e) if e.kind() == NotFound => Ok(None),
        Err(e) => Err(Error::io("open", &label(hive, key), e)),
    }
}

pub fn read(hive: Hive, view: View, key: &str, name: &str) -> Result<State> {
    let Some(k) = open(hive, view, key, KEY_READ)? else {
        return Ok(State::absent());
    };
    match k.get_raw_value(name) {
        Ok(raw) => Ok(State::present(Value::Registry(decode(&raw)))),
        Err(e) if e.kind() == NotFound => Ok(State::absent()),
        Err(e) => Err(Error::io("read", &label(hive, key), e)),
    }
}

pub fn write(hive: Hive, view: View, key: &str, name: &str, data: &RegData) -> Result<()> {
    let value = encode(data)?;
    root(hive)
        .create_subkey_with_flags(key, KEY_SET_VALUE | flags(view))
        .and_then(|(k, _)| k.set_raw_value(name, &value))
        .map_err(|e| Error::io("write", &label(hive, key), e))
}

pub fn delete(hive: Hive, view: View, key: &str, name: &str) -> Result<()> {
    let Some(k) = open(hive, view, key, KEY_SET_VALUE)? else {
        return Ok(());
    };
    match k.delete_value(name) {
        Err(e) if e.kind() != NotFound => Err(Error::io("clear", &label(hive, key), e)),
        _ => Ok(()),
    }
}

pub fn missing_key(hive: Hive, view: View, key: &str) -> Result<Option<String>> {
    let ends = key
        .match_indices('\\')
        .map(|(i, _)| i)
        .chain(std::iter::once(key.len()));
    for end in ends {
        if open(hive, view, &key[..end], KEY_QUERY_VALUE)?.is_none() {
            return Ok(Some(key[..end].to_owned()));
        }
    }
    Ok(None)
}

/// Deletes `key` and its parents up to `top`, stopping at the first one in use.
pub fn remove_empty(hive: Hive, view: View, key: &str, top: &str) -> Result<()> {
    let mut current = key;
    while current.len() >= top.len() {
        if let Some(k) = open(hive, view, current, KEY_READ)? {
            let info = k
                .query_info()
                .map_err(|e| Error::io("inspect", &label(hive, current), e))?;
            if info.sub_keys > 0 || info.values > 0 {
                break;
            }
            drop(k);
            root(hive)
                .delete_subkey_with_flags(current, flags(view))
                .map_err(|e| Error::io("remove", &label(hive, current), e))?;
        }
        match current.rfind('\\') {
            Some(i) => current = &current[..i],
            None => break,
        }
    }
    Ok(())
}

fn decode(raw: &RegValue) -> RegData {
    let typed = match raw.vtype {
        REG_DWORD => u32::from_reg_value(raw).ok().map(RegData::Dword),
        REG_QWORD => u64::from_reg_value(raw).ok().map(RegData::Qword),
        REG_SZ => String::from_reg_value(raw).ok().map(RegData::Sz),
        REG_EXPAND_SZ => String::from_reg_value(raw).ok().map(RegData::ExpandSz),
        REG_MULTI_SZ => Vec::<String>::from_reg_value(raw)
            .ok()
            .map(RegData::MultiSz),
        _ => None,
    };
    // Keep the exact bytes whenever the readable form would lose something.
    typed
        .filter(|t| encode(t).is_ok_and(|v| v.bytes == raw.bytes))
        .unwrap_or_else(|| RegData::Raw {
            vtype: raw.vtype.clone() as u32,
            hex: raw.bytes.iter().map(|b| format!("{b:02x}")).collect(),
        })
}

fn encode(data: &RegData) -> Result<RegValue> {
    Ok(match data {
        RegData::Dword(v) => v.to_reg_value(),
        RegData::Qword(v) => v.to_reg_value(),
        RegData::Sz(v) => v.to_reg_value(),
        RegData::ExpandSz(v) => RegValue {
            vtype: REG_EXPAND_SZ,
            ..v.to_reg_value()
        },
        RegData::MultiSz(v) => v.to_reg_value(),
        RegData::Raw { vtype, hex } => RegValue {
            bytes: guarded(unhex(hex)?),
            vtype: reg_type(*vtype)?,
        },
    })
}

/// Windows extends an unterminated string by two bytes if the memory right after it
/// happens to be zero. Non-zero bytes in the spare capacity keep the data exact.
fn guarded(mut bytes: Vec<u8>) -> Vec<u8> {
    let len = bytes.len();
    bytes.extend([0xff; 4]);
    bytes.truncate(len);
    bytes
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    let bad = || Error::Invalid("registry data is not valid hex".into());
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return Err(bad());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| bad()))
        .collect()
}

fn reg_type(value: u32) -> Result<RegType> {
    [
        REG_NONE,
        REG_SZ,
        REG_EXPAND_SZ,
        REG_BINARY,
        REG_DWORD,
        REG_DWORD_BIG_ENDIAN,
        REG_LINK,
        REG_MULTI_SZ,
        REG_RESOURCE_LIST,
        REG_FULL_RESOURCE_DESCRIPTOR,
        REG_RESOURCE_REQUIREMENTS_LIST,
        REG_QWORD,
    ]
    .into_iter()
    .find(|t| t.clone() as u32 == value)
    .ok_or_else(|| Error::Invalid(format!("unknown registry type {value}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key under HKCU, removed even when the test fails.
    struct TestKey(String);

    impl TestKey {
        fn new() -> Self {
            Self(format!("Software\\WccTests-{}", uuid::Uuid::new_v4()))
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = root(Hive::HKCU).delete_subkey_all(&self.0);
        }
    }

    const H: Hive = Hive::HKCU;
    const V: View = View::Bit64;

    #[test]
    fn every_type_survives_a_round_trip() {
        let t = TestKey::new();
        for data in [
            RegData::Dword(u32::MAX),
            RegData::Qword(u64::MAX),
            RegData::Sz("héllo".into()),
            RegData::Sz(String::new()),
            RegData::ExpandSz("%TEMP%\\x".into()),
            RegData::MultiSz(vec!["a".into(), "b".into()]),
            RegData::Raw {
                vtype: 3,
                hex: "00ff10".into(),
            },
            // An unterminated string, which some installers write.
            RegData::Raw {
                vtype: 1,
                hex: "4100".into(),
            },
            // A DWORD with the wrong length.
            RegData::Raw {
                vtype: 4,
                hex: "01".into(),
            },
        ] {
            write(H, V, &t.0, "v", &data).unwrap();
            let state = read(H, V, &t.0, "v").unwrap();
            assert_eq!(state, State::present(Value::Registry(data)));
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(serde_json::from_str::<State>(&json).unwrap(), state);
        }
    }

    #[test]
    fn unterminated_strings_are_never_extended() {
        let t = TestKey::new();
        for (vtype, hex) in [(1, "4100"), (2, "41004200"), (7, "4100"), (1, "41")] {
            let data = RegData::Raw {
                vtype,
                hex: hex.into(),
            };
            // Repeated, because the outcome used to depend on nearby memory.
            for _ in 0..100 {
                write(H, V, &t.0, "v", &data).unwrap();
                let state = read(H, V, &t.0, "v").unwrap();
                assert_eq!(state, State::present(Value::Registry(data.clone())));
            }
        }
    }

    #[test]
    fn missing_values_and_keys_are_absent() {
        let t = TestKey::new();
        assert_eq!(read(H, V, &t.0, "v").unwrap(), State::absent());
        delete(H, V, &t.0, "v").unwrap();
        write(H, V, &t.0, "other", &RegData::Dword(1)).unwrap();
        assert_eq!(read(H, V, &t.0, "v").unwrap(), State::absent());
    }

    #[test]
    fn removes_only_empty_keys_it_created() {
        let t = TestKey::new();
        let deep = format!("{}\\a\\b", t.0);
        assert_eq!(missing_key(H, V, &deep).unwrap(), Some(t.0.clone()));
        write(H, V, &deep, "v", &RegData::Dword(1)).unwrap();
        assert_eq!(missing_key(H, V, &deep).unwrap(), None);
        remove_empty(H, V, &deep, &t.0).unwrap();
        assert!(open(H, V, &deep, KEY_READ).unwrap().is_some());

        write(H, V, &format!("{}\\a", t.0), "keep", &RegData::Dword(1)).unwrap();
        delete(H, V, &deep, "v").unwrap();
        remove_empty(H, V, &deep, &t.0).unwrap();
        assert!(open(H, V, &deep, KEY_READ).unwrap().is_none());
        assert!(open(H, V, &format!("{}\\a", t.0), KEY_READ)
            .unwrap()
            .is_some());
    }

    #[test]
    fn denied_access_is_reported_as_such() {
        let err = write(Hive::HKLM, V, "SAM\\SAM", "v", &RegData::Dword(1)).unwrap_err();
        assert_eq!(err.code(), "accessDenied");
    }
}
