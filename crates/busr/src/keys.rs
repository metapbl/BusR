//! 인증키 보관(OS 보관소, DBR D032)과 인증키 창의 판정 (원본 【6-19】, F6).
//!
//! 키는 OS 보관소와 메모리에만 둔다. ini·로그·오류 문구에 싣지 않는다 (DBR D014, DBR D046).
//! 키를 담은 타입에는 `Debug`를 두지 않는다.

use busr_core::api::KeyCheck;

/// OS 보관소의 서비스 이름. 사용자 이름 자리에 "main"·"back"
/// DBR(`DJ_Bus_Drive_Recorder`)과 다른 항목: 한쪽 [삭제]가 다른 프로그램을 끊지 않게 (D008).
/// 프로그램 이름이 `BusR`로 바뀌어도 그대로 둔다: 바꾸면 저장한 인증키를 못 찾는다 (D030)
const SERVICE: &str = "Seoul_Bus_Drive_Recorder";
const MAIN: &str = "main";
const BACK: &str = "back";
/// 원본 64자리 인증키
const KEY_LEN: usize = 64;

/// 저장 실패 안내 (PRD F6 수용 기준 원문)
pub const SAVE_FAILED: &str = "인증키를 OS 보관소에 저장하지 못했습니다. 이번 실행 동안만 사용하고, 다음 실행 때 다시 입력해야 합니다.";
/// 메인 키는 저장했고 보조 키만 저장·삭제하지 못했을 때 안내 (DBR D046)
pub const BACK_SAVE_FAILED: &str = "보조 인증키를 OS 보관소에 반영하지 못했습니다. 메인 키는 저장됐습니다. 다음 실행 때 [인증키 입력]에서 보조 키를 다시 확인하세요.";
/// 시작 때 읽기 실패 안내 (DBR D046, 저장 실패와 같은 취지)
pub const LOAD_FAILED: &str = "OS 보관소에서 인증키를 읽지 못했습니다. [설정] → [인증키 입력]에서 다시 입력하면 이번 실행 동안 사용합니다.";
/// 삭제 실패 안내
pub const DELETE_FAILED: &str =
    "OS 보관소에서 인증키를 지우지 못했습니다. 이번 실행에서는 인증키 없이 동작합니다.";

/// 보관소 조작. 실패 내용은 버린다 (키가 섞일 수 있는 오류 문구를 화면·로그에 싣지 않으려고).
pub trait Store {
    /// 없으면 `Ok(None)`
    fn get(&self, user: &str) -> Result<Option<String>, ()>;
    fn set(&self, user: &str, value: &str) -> Result<(), ()>;
    /// 없으면 성공으로 본다
    fn delete(&self, user: &str) -> Result<(), ()>;
}

/// OS 보관소 (Windows 자격 증명 관리자, macOS 키체인)
pub struct Os;

impl Store for Os {
    fn get(&self, user: &str) -> Result<Option<String>, ()> {
        let entry = keyring::Entry::new(SERVICE, user).map_err(drop)?;
        match entry.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn set(&self, user: &str, value: &str) -> Result<(), ()> {
        let entry = keyring::Entry::new(SERVICE, user).map_err(drop)?;
        entry.set_password(value).map_err(drop)
    }

    fn delete(&self, user: &str) -> Result<(), ()> {
        let entry = keyring::Entry::new(SERVICE, user).map_err(drop)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }
}

/// 메인·보조 인증키 (보조는 빈 문자열일 수 있다)
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Keys {
    pub main: String,
    pub back: String,
}

/// 시작 때 읽기. 실패하면 키 없이 시작하고 안내를 띄운다 (DBR D046).
pub fn load(store: &impl Store) -> (Keys, Option<&'static str>) {
    let read = || -> Result<Keys, ()> {
        Ok(Keys {
            main: store.get(MAIN)?.unwrap_or_default(),
            back: store.get(BACK)?.unwrap_or_default(),
        })
    };
    match read() {
        Ok(keys) => (keys, None),
        Err(()) => (Keys::default(), Some(LOAD_FAILED)),
    }
}

/// 저장. 빈 보조 키는 보관소에서 지운다. 메인 키를 못 쓰면 [`SAVE_FAILED`](키는 메모리에만, DBR D046),
/// 보조 키만 못 쓰면 [`BACK_SAVE_FAILED`](메인 키는 보관소에 있다).
pub fn save(store: &impl Store, keys: &Keys) -> Result<(), &'static str> {
    store.set(MAIN, &keys.main).map_err(|()| SAVE_FAILED)?;
    if keys.back.is_empty() {
        store.delete(BACK)
    } else {
        store.set(BACK, &keys.back)
    }
    .map_err(|()| BACK_SAVE_FAILED)
}

/// [삭제] (DBR D045): 메인·보조 모두 지운다.
pub fn delete(store: &impl Store) -> Result<(), &'static str> {
    store
        .delete(MAIN)
        .and(store.delete(BACK))
        .map_err(|()| DELETE_FAILED)
}

/// [입력]을 누를 수 있는가: 메인 64자, 보조는 비었거나 64자 (원본 `_check_len`, 앞뒤 공백 무시)
pub fn valid_key(main: &str, back: &str) -> bool {
    let back = back.trim().chars().count();
    main.trim().chars().count() == KEY_LEN && (back == 0 || back == KEY_LEN)
}

/// 확인 결과에 따른 인증키 창의 다음 상태 (원본 `_on_verified`)
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 저장한다. `limited`: 한도 초과 키가 있다 (유효로 보고 로그 한 줄)
    Accept { limited: bool },
    /// 빨간 글씨로 보이고 저장하지 않는다
    Refuse(String),
}

pub fn verdict(main: &KeyCheck, back: Option<&KeyCheck>) -> Verdict {
    let problem = |check: &KeyCheck| match check {
        KeyCheck::Valid | KeyCheck::Limit => None,
        KeyCheck::Rejected => Some("등록되지 않은 인증키".to_owned()),
        KeyCheck::Code(code) => Some(format!("오류코드: {code}")),
        // 원본은 예외 문구를 보이지만 키가 든 URL이 섞여 버린다 (DBR D014)
        KeyCheck::Error => Some("오류: 서버 응답을 받지 못했습니다".to_owned()),
    };
    if let Some(p) = problem(main) {
        return Verdict::Refuse(format!("메인키: {p}"));
    }
    if let Some(p) = back.and_then(problem) {
        return Verdict::Refuse(format!("보조키: {p}"));
    }
    Verdict::Accept {
        limited: *main == KeyCheck::Limit || back == Some(&KeyCheck::Limit),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use busr_core::config::Config;

    use super::*;

    /// 가짜 보관소. `broken`이면 모든 조작이, `broken_back`이면 보조 키 쓰기·지우기가 실패한다.
    #[derive(Default)]
    struct Fake {
        items: RefCell<HashMap<String, String>>,
        broken: bool,
        broken_back: bool,
    }

    impl Store for Fake {
        fn get(&self, user: &str) -> Result<Option<String>, ()> {
            if self.broken {
                return Err(());
            }
            Ok(self.items.borrow().get(user).cloned())
        }
        fn set(&self, user: &str, value: &str) -> Result<(), ()> {
            if self.broken || (self.broken_back && user == BACK) {
                return Err(());
            }
            self.items
                .borrow_mut()
                .insert(user.to_owned(), value.to_owned());
            Ok(())
        }
        fn delete(&self, user: &str) -> Result<(), ()> {
            if self.broken || (self.broken_back && user == BACK) {
                return Err(());
            }
            self.items.borrow_mut().remove(user);
            Ok(())
        }
    }

    fn key(c: char) -> String {
        c.to_string().repeat(KEY_LEN)
    }

    #[test]
    fn keys_service_is_not_dbr() {
        // DBR 키를 읽거나 지우지 않는다 (D008)
        assert_eq!(SERVICE, "Seoul_Bus_Drive_Recorder");
        assert_ne!(SERVICE, "DJ_Bus_Drive_Recorder");
    }

    #[test]
    fn keys_valid_key_checks_length() {
        assert!(valid_key(&key('a'), ""));
        assert!(valid_key(&key('a'), &key('b')));
        assert!(valid_key(&format!(" {} ", key('a')), "  "));
        assert!(!valid_key("", ""));
        assert!(!valid_key(&key('a')[1..], ""));
        assert!(!valid_key(&format!("{}a", key('a')), ""));
        assert!(!valid_key(&key('a'), "b"));
    }

    #[test]
    fn keys_verdict_follows_original() {
        use KeyCheck::{Code, Error, Limit, Rejected, Valid};
        let refuse = |s: &str| Verdict::Refuse(s.to_owned());
        let cases = [
            (Valid, None, Verdict::Accept { limited: false }),
            (Valid, Some(Valid), Verdict::Accept { limited: false }),
            (Limit, None, Verdict::Accept { limited: true }),
            (Valid, Some(Limit), Verdict::Accept { limited: true }),
            (
                Rejected,
                Some(Valid),
                refuse("메인키: 등록되지 않은 인증키"),
            ),
            (
                Rejected,
                Some(Rejected),
                refuse("메인키: 등록되지 않은 인증키"),
            ),
            (
                Valid,
                Some(Rejected),
                refuse("보조키: 등록되지 않은 인증키"),
            ),
            (Code("8".into()), None, refuse("메인키: 오류코드: 8")),
            (Valid, Some(Code("7".into())), refuse("보조키: 오류코드: 7")),
            (
                Error,
                None,
                refuse("메인키: 오류: 서버 응답을 받지 못했습니다"),
            ),
        ];
        for (main, back, want) in cases {
            assert_eq!(verdict(&main, back.as_ref()), want, "{main:?} {back:?}");
        }
    }

    #[test]
    fn keys_save_load_delete_round_trip() {
        let store = Fake::default();
        let both = Keys {
            main: key('a'),
            back: key('b'),
        };
        assert_eq!(save(&store, &both), Ok(()));
        assert!(load(&store) == (both, None));
        // 보조 키를 비우면 보관소에서도 지운다
        let main_only = Keys {
            main: key('c'),
            back: String::new(),
        };
        assert_eq!(save(&store, &main_only), Ok(()));
        assert!(load(&store) == (main_only, None));
        assert_eq!(delete(&store), Ok(()));
        assert!(load(&store) == (Keys::default(), None));
        assert!(store.items.borrow().is_empty());
    }

    /// 실제 키체인에 저장·읽기·지우기. 앱이 쓰는 이름("main"·"back")은 건드리지 않는다.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "실제 키체인을 쓴다. GitHub의 Mac 서버에서 --ignored로 돌린다"]
    fn keys_keychain_round_trip() {
        const USER: &str = "test";
        assert_eq!(Os.set(USER, &key('a')), Ok(()));
        assert_eq!(Os.get(USER), Ok(Some(key('a'))));
        assert_eq!(Os.set(USER, &key('b')), Ok(()));
        assert_eq!(Os.get(USER), Ok(Some(key('b'))));
        assert_eq!(Os.delete(USER), Ok(()));
        assert_eq!(Os.get(USER), Ok(None));
    }

    #[test]
    fn keys_store_failure_notices_and_no_key_in_ini() {
        let store = Fake {
            broken: true,
            ..Fake::default()
        };
        let keys = Keys {
            main: key('k'),
            back: String::new(),
        };
        assert_eq!(
            save(&store, &keys),
            Err(
                "인증키를 OS 보관소에 저장하지 못했습니다. 이번 실행 동안만 사용하고, 다음 실행 때 다시 입력해야 합니다."
            )
        );
        // 보조 키만 실패 → 메인 키는 보관소에 있다 (다음 실행 때 읽힘)
        let half = Fake {
            broken_back: true,
            ..Fake::default()
        };
        let both = Keys {
            main: key('k'),
            back: key('b'),
        };
        assert_eq!(save(&half, &both), Err(BACK_SAVE_FAILED));
        assert_eq!(load(&half).0.main, both.main);
        // 시작 때 읽기 실패 → 키 없이 안내
        assert!(load(&store) == (Keys::default(), Some(LOAD_FAILED)));
        assert!(LOAD_FAILED.contains("OS 보관소") && LOAD_FAILED.contains("이번 실행 동안"));
        assert_eq!(delete(&store), Err(DELETE_FAILED));
        // 저장 실패 뒤 설정을 저장해도 ini에 키가 없다
        let ini = std::env::temp_dir().join(format!("busr_keys_test_{}.ini", std::process::id()));
        let _ = std::fs::remove_file(&ini);
        Config::default().save(&ini).expect("ini 저장");
        let text = std::fs::read_to_string(&ini).expect("ini 읽기");
        let _ = std::fs::remove_file(&ini);
        assert!(!text.contains(&keys.main));
    }
}
