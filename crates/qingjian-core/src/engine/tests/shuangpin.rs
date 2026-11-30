//! 双拼。

use super::*;

#[test]
fn shuangpin_decodes_keys_before_lookup_and_shows_full_pinyin() {
    let mut engine = xiaohe();
    engine.set_input("kdfa");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "开发");
    assert_eq!(query.marked_text(), "kai'fa");
    assert_eq!(query.marked_cursor(), 6);
    assert_eq!(query.text, "kdfa");
    assert!(query.decoded_keys);
    // 末尾落单的键是声母前缀：`kdf` = kai f…
    engine.set_input("kdf");
    let query = engine.query().unwrap();
    assert_eq!(query.marked_text(), "kai'f");
    assert_eq!(query.candidates.items[0].text, "开放");
    // 配不出音节的键原样留作尾巴
    engine.set_input("kdbl");
    let query = engine.query().unwrap();
    assert_eq!(query.marked_text(), "kai'bl");
    assert_eq!(query.tail, "bl");
    assert_eq!(query.candidates.items[0].text, "开");
}

#[test]
fn shuangpin_commit_consumes_keys_per_syllable() {
    let mut engine = xiaohe();
    engine.set_input("kdfave");
    let query = engine.query().unwrap();
    let kaifa = query
        .candidates
        .items
        .iter()
        .find(|c| c.text == "开发")
        .cloned()
        .unwrap();
    engine.commit(&kaifa);
    assert_eq!(engine.composition().text(), "ve");
    assert_eq!(engine.query().unwrap().marked_text(), "zhe");
    // 未打完的最后一个键也被候选吃掉
    engine.set_input("kdf");
    let kaifang = engine.query().unwrap().candidates.items[0].clone();
    engine.commit(&kaifang);
    assert!(engine.composition().is_empty());
}

#[test]
fn shuangpin_records_choices_by_full_pinyin() {
    let mut engine = xiaohe();
    engine.set_input("kdfa");
    let query = engine.query().unwrap();
    // 两键定局：`fa` 不再按前缀放宽成 fan / fang
    assert!(query.candidates.items.iter().all(|c| c.text != "开饭"));
    let kaifa = query.candidates.items[0].clone();
    assert_eq!(kaifa.text, "开发");
    engine.commit(&kaifa);
    // 学习记的是全拼 kaifa：切回全拼、同样的拼音也受益
    assert!(engine.recent_commits.last().unwrap().same_input("kaifa"));
}

#[test]
fn shuangpin_treats_letter_prefixes_as_syllables() {
    let mut engine = xiaohe();
    engine.set_input("v");
    assert_eq!(engine.query().unwrap().marked_text(), "zh");
    engine.set_input("u1");
    assert_eq!(engine.query().unwrap().marked_text(), "u1");
}

#[test]
fn microsoft_semicolon_is_a_final_only_after_a_lone_initial() {
    let mut engine = engine();
    engine.set_shuangpin(Some(Scheme::Microsoft));
    engine.set_input("x");
    assert!(engine.takes_semicolon());
    engine.push(';');
    assert!(!engine.takes_semicolon());
    assert!(!engine.raw_mode());
    assert_eq!(engine.query().unwrap().marked_text(), "xing");
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("x");
    assert!(!engine.takes_semicolon());
}

#[test]
fn shuangpin_raw_commit_does_not_learn_decodable_keys_as_english() {
    let mut engine = xiaohe();
    engine.set_input("nihc");
    assert!(!looks_like_english_word_in(&engine));
    engine.set_input("gist");
    assert!(looks_like_english_word_in(&engine));
}

#[test]
fn sogou_umlaut_key_decodes_to_standard_pinyin() {
    // 搜狗的 ü 键与 j / q / x / y 拼出 jy 这类不合法的音节，解不出时规范化为 ju / qu / xu / yu。
    let mut engine = engine();
    engine.set_shuangpin(Some(Scheme::Sogou));
    for (keys, pinyin) in [("jy", "ju"), ("qy", "qu"), ("xy", "xu"), ("yy", "yu")] {
        engine.set_input(keys);
        assert_eq!(engine.query().unwrap().marked_text(), pinyin, "{keys}");
    }
    // 同键已有的合法读法仍优先：`gy` 是 guai 不是 gu。
    engine.set_input("gy");
    assert_eq!(engine.query().unwrap().marked_text(), "guai");
}

#[test]
fn fuzzy_shuangpin_accepts_suang_and_consumes_only_its_keys() {
    // 自然码 sd = s + uang → suang，开 s/sh 模糊音后应查到 双，上屏只吃这两个键、不残留尾巴。
    let dictionary =
        Dictionary::parse("双\tshuang\t9000\n人\tren\t8000\n双人\tshuang ren\t12000\n").unwrap();
    let mut engine = Engine::new(dictionary);
    engine.set_shuangpin(Some(Scheme::Ziranma));
    engine.set_fuzzy(FuzzyRules {
        s_sh: true,
        ..FuzzyRules::default()
    });
    for keys in ["sd", "sdre"] {
        engine.set_input(keys);
        let shuang = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .find(|c| c.text == "双")
            .unwrap_or_else(|| panic!("{keys} 缺少双"));
        assert_eq!(engine.commit(&shuang), "双");
        assert_eq!(engine.composition().text(), &keys[2..], "{keys}");
    }
}

#[test]
fn fuzzy_decoding_keeps_suang_only_when_enabled() {
    // 解码层：s/sh 开着才把 sd 解成 suang；关掉或换成不相关的 n/l 都解不出。
    let decode = |rules| Scheme::Ziranma.decode_fuzzy("sd", rules).pinyin().to_owned();
    assert_eq!(
        decode(FuzzyRules {
            s_sh: true,
            ..FuzzyRules::default()
        }),
        "suang"
    );
    assert_eq!(decode(FuzzyRules::default()), "");
    assert_eq!(
        decode(FuzzyRules {
            n_l: true,
            ..FuzzyRules::default()
        }),
        ""
    );
}

#[test]
fn fuzzy_final_syllable_consumes_all_its_keys() {
    // `cuqk` 解成 `cuqing`：选 出勤（chu qin）要吃完 `qing` 的四个字母，
    // 不能因为 `qin` 原样能对上 `qing` 的前三个就只吃三个、把 `qk` 留在缓冲区。
    let dictionary = Dictionary::parse("出勤\tchu qin\t1000\n").unwrap();
    let mut engine = Engine::new(dictionary);
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_fuzzy(FuzzyRules {
        c_ch: true,
        in_ing: true,
        ..FuzzyRules::default()
    });
    engine.set_input("cuqk");
    let chuqin = engine
        .query()
        .unwrap()
        .candidates
        .items
        .into_iter()
        .find(|c| c.text == "出勤")
        .unwrap();
    engine.commit(&chuqin);
    assert!(
        engine.composition().is_empty(),
        "残留：{}",
        engine.composition().text()
    );
}
