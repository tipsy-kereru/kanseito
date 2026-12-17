//! E2E 준비용: `KANSEITO_THEME_OUT` 폴더에 테스트 GIF 6종을 만든다(저장소에는 GIF를 넣지 않음).
//! `KANSEITO_THEME_OUT=<임시 home>\theme cargo test --test gen_theme -- --ignored`

#[test]
#[ignore = "E2E 준비 도구: 명시적으로만 실행"]
fn write_test_theme() {
    let out = std::env::var_os("KANSEITO_THEME_OUT").expect("KANSEITO_THEME_OUT 필요");
    kanseito::gif::write_test_theme(std::path::Path::new(&out)).unwrap();
}
