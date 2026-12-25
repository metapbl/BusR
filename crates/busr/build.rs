//! Windows 실행 파일에 아이콘(`assets/bus.res`, `assets/make_res.py`로 만듦)을 넣는다.

fn main() {
    let res = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/bus.res");
    println!("cargo::rerun-if-changed={res}");
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        println!("cargo::rustc-link-arg-bins={res}");
    }
}
