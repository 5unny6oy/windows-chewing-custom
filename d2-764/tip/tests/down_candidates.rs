#[path="../src/text_service/d2_migration.rs"]
mod migration;
use chewing::editor::{Editor, LanguageMode};
use chewing::input::{KeyboardEvent, keycode, keysym};

#[test]
fn down_opens_candidates_with_packaged_stable_dictionary() {
    let dictionary = std::env::var("CHEWING_TEST_DICTIONARY")
        .expect("Set CHEWING_TEST_DICTIONARY to the packaged stable Dictionary folder");
    let user = std::env::temp_dir().join(format!("chewing-down-test-{}", std::process::id()));
    std::fs::create_dir_all(&user).unwrap();
    let mut editor = Editor::chewing(
        Some(format!("{};{}", user.display(), dictionary)),
        Some(user.to_string_lossy().into_owned()),
    ).unwrap();
    editor.set_editor_options(|opt| {
        opt.language_mode = LanguageMode::Chinese;
        opt.disable_auto_learn_phrase = true;
    });
    // Standard layout: ㄘ ㄜ fourth tone, then Down.
    for (code, symbol) in [
        (keycode::KEY_H, keysym::SYM_LOWER_H),
        (keycode::KEY_K, keysym::SYM_LOWER_K),
        (keycode::KEY_4, keysym::SYM_4),
        (keycode::KEY_DOWN, keysym::SYM_DOWN),
    ] {
        let previous_cursor = editor.cursor();
        editor.process_keyevent(KeyboardEvent::builder().code(code).ksym(symbol).build());
        if symbol == keysym::SYM_DOWN {
            println!("Down: cursor {} -> {}, selecting = {}", previous_cursor, editor.cursor(), editor.is_selecting());
        }
    }
    assert!(editor.is_selecting(), "Down must enter selection mode");
    assert!(!editor.all_candidates().unwrap().is_empty());
    drop(editor);
    // Keep the isolated temporary dictionary as diagnostic evidence.
}

#[test]
fn copied_profiles() {
    use chewing_tip_core::config::Config;
    let cfg = Config::from_reg().unwrap().chewing_tsf;
    println!("Loaded default_off={} auto_close={} only_input={} native={} ctrl={} ctrl_shift={}", cfg.default_off, cfg.auto_close_on_blur,cfg.only_open_in_input,cfg.native_ctrl_space,cfg.easy_symbols_with_shift,cfg.easy_symbols_with_shift_ctrl);
    for kind in ["legacy","both"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../build/profile-{kind}"));
        if !path.join("chewing.dat").exists() {continue}
        if kind=="both" {
            let original=std::fs::read(path.join("v4/user_dict.csv")).unwrap();
            let backup=path.join("v4/user_dict.csv.before-D2-764");
            if !backup.exists() {
                assert!(migration::refresh(&path).unwrap());
                assert_eq!(original,std::fs::read(backup).unwrap());
            }
            assert!(!migration::refresh(&path).unwrap());
            assert_eq!(std::fs::read(path.join("v4/user_dict.csv")).unwrap(),std::fs::read(path.join("../profile-legacy/v4/user_dict.csv")).unwrap());
        }
        let mut editor=Editor::chewing(Some(std::env::var("CHEWING_TEST_DICTIONARY").unwrap()),Some(path.to_str().unwrap().to_owned())).unwrap();
        assert!(path.join("v4/user_dict.csv").is_file());
        editor.set_editor_options(|o| {o.language_mode=LanguageMode::Chinese; o.disable_auto_learn_phrase=true;});
        for k in b"hk4" {editor.process_keyevent(chewing::input::keymap::map_ascii(&chewing::input::keymap::QWERTY_MAP,*k));}
        assert!(!editor.display().is_empty());
        println!("{kind}: {}",editor.display());
    }
}
