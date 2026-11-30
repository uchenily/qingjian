//! 英文模式与中英混输。

use super::*;
use crate::sentence::SentenceScorer;

/// 神经重打分不该扭曲「要不要切英文尾段」的结构性判断：`xnwftibuysdjxb`（小鹤）应整句读成
/// 「小问题不用担心」，不能因为重打分偏爱短头段「小问题」就错切成「小问题 + buys + 担心」。
/// `mixed_beats_plain` 用静态语言模型比，不参与重打分。
#[test]
fn neural_rescoring_does_not_break_english_tail_split_decision() {
    const DICT: &str = "
小	xiao	900000
晓	xiao	800000
问题	wen ti	800000
小问题	xiao wen ti	700000
不	bu	600000
步	bu	500000
用	yong	500000
拥	yong	400000
担	dan	400000
心	xin	400000
新	xin	300000
不用担心	bu yong dan xin	600000
不用担心	bu yong dan xin	550000
";
    /// 偏爱短头段「小问题」，给长整句极低分，模拟重打分扭曲比分的极端情形。
    struct PrefersShortHead;
    impl SentenceScorer for PrefersShortHead {
        fn score(&self, _context: &str, _keys: &str, texts: &[&str]) -> Vec<f64> {
            texts
                .iter()
                .map(|t| if *t == "小问题" { 0.0 } else { -100.0 })
                .collect()
        }
    }
    let mut engine = Engine::new(Dictionary::parse(DICT).unwrap())
        .with_english(WordList::parse("buys	buys	3930
").unwrap())
        .with_sentence_scorer(Box::new(PrefersShortHead), Some(1.0), None, None);
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("xnwftibuysdjxb");
    let query = engine.query().unwrap();
    let first = &query.candidates.items[0];
    assert_eq!(
        first.text, "小问题不用担心",
        "不应被重打分错切成含英文 buys 的候选，实际：{:?}",
        query.candidates.items.iter().map(|c| &c.text).collect::<Vec<_>>()
    );
    assert!(
        !query.candidates.items.iter().any(|c| c.text.contains("buys")),
        "不应出现含英文 buys 的候选，实际：{:?}",
        query.candidates.items.iter().map(|c| &c.text).collect::<Vec<_>>()
    );
}

#[test]
fn english_word_ranks_first_when_input_is_unlikely_pinyin() {
    let words = WordList::parse("hello\nchina\nGitHub\tgithub\n").unwrap();
    let mut engine = engine().with_english(words);

    engine.set_input("hello"); // he l… l… o：中间有声母缩写
    let all: Vec<String> = engine
        .query()
        .unwrap()
        .candidates
        .items
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert_eq!(all[0], "hello");

    engine.set_input("github"); // gi 不是音节 → 切不动
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "GitHub");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::English);
    let word = query.candidates.items[0].clone();
    assert_eq!(engine.commit(&word), "GitHub");
    assert!(engine.composition().is_empty());

    // china 是干净的 chi na，中文候选（词库里没有就只有英文）排前；这里词库没有 chi na，英文仍在第一位
    engine.set_input("china");
    assert_eq!(engine.query().unwrap().candidates.items[0].text, "china");
}

#[test]
fn shuangpin_english_tail_joins_the_sentence() {
    let dictionary = Dictionary::parse("我\two\t9000\n想\txiang\t9000\n学\txue\t9000\n").unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("python\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("woxlxtpython");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我想学python");
    assert_eq!(engine.commit(&query.candidates.items[0]), "我想学python");
    assert!(engine.composition().is_empty());
}

#[test]
fn shuangpin_english_word_can_appear_before_more_chinese() {
    let dictionary = Dictionary::parse(
        "我\two\t9000\n想\txiang\t9000\n学\txue\t9000\n好\thao\t9000\n需\txu\t9000\n要\tyao\t9000\n怎\tzen\t9000\n么\tme\t9000\n办\tban\t9000\n",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("python\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("woxlxthcpythonxuyczfmebj");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我想学好python需要怎么办");
    assert_eq!(
        engine.commit(&query.candidates.items[0]),
        "我想学好python需要怎么办"
    );
    assert!(engine.composition().is_empty());
}

#[test]
fn uppercase_english_tail_joins_the_sentence() {
    // `woxlxtRust` / `woxiangxueRust`：大写字母开头的英文词接在拼音后，不触发「临时打英文」提交。
    let dict_src = "我\two\t9000\n想\txiang\t9000\n学\txue\t9000\n";
    let words_src = "Rust\n";
    // 全拼
    let mut engine = Engine::new(Dictionary::parse(dict_src).unwrap())
        .with_english(WordList::parse(words_src).unwrap());
    engine.set_input("woxiangxueRust");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我想学Rust");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::Sentence);
    // 双拼
    let mut engine = Engine::new(Dictionary::parse(dict_src).unwrap())
        .with_english(WordList::parse(words_src).unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("woxlxtRust");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我想学Rust");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::Sentence);
}
/// 双拼下尾段既能解码成拼音又是英文词时（`meds` → me+ds → 么东，与英文 meds 竞争），
/// 拼音整句应胜出，不能把英文词原样塞进中文（`veuiufmedsxi` → "这是什么东西"，不是 "这是神meds系"）。
#[test]
fn shuangpin_pinyin_like_tail_beats_english_word() {
    let dictionary = Dictionary::parse(
        "这	zhe	9000
是	shi	9000
什	shen	9000
么	me	9000
东	dong	9000
西	xi	9000
\
         这是什么	zhe shi shen me	8000
东西	dong xi	8000
这是什么东西	zhe shi shen me dong xi	9000
",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("meds\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("veuiufmedsxi");
    let query = engine.query().unwrap();
    // 切分应是完整拼音，不是 头段 + 英文尾
    assert_eq!(query.tail, "");
    let first = &query.candidates.items[0];
    assert_eq!(first.text, "这是什么东西");
    // 不能出现把 meds 原样塞进中文的候选
    assert!(
        !query
            .candidates
            .items
            .iter()
            .any(|c| c.text.contains("meds")),
        "不应出现含英文 meds 的候选，实际：{:?}",
        query
            .candidates
            .items
            .iter()
            .map(|c| &c.text)
            .collect::<Vec<_>>()
    );
}

#[test]
fn punctuation_after_shuangpin_keeps_chinese_candidates() {
    let dictionary = Dictionary::parse("我\two\t9000\n想\txiang\t9000\n学\txue\t9000\n").unwrap();
    let mut engine = Engine::new(dictionary);
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("woxlxt?!");
    let query = engine.query().unwrap();
    assert!(!engine.raw_mode());
    assert!(!query.candidates.items.is_empty());
}

#[test]
fn usage_meter_counts_hanzi_words_and_english_words_per_commit() {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let mut engine = engine().with_usage_meter(Box::new(MemoryMeter(recorded.clone())));
    engine.set_input("kaifa");
    let kaifa = engine.query().unwrap().candidates.items[0].clone();
    assert_eq!(kaifa.text, "开发");
    engine.commit(&kaifa);
    // 拼音回车不算英文词，像英文的字母串才算
    engine.set_input("hao");
    engine.take_raw();
    engine.set_input("gist");
    engine.take_raw();
    let recorded = recorded.lock().unwrap();
    assert_eq!(
        recorded[0],
        Usage {
            hanzi: 2,
            words: 1,
            english_words: 0,
            commits: 1
        }
    );
    assert_eq!(recorded[1].english_words, 0);
    assert_eq!(recorded[1].commits, 1);
    assert_eq!(recorded[2].english_words, 1);
    assert_eq!(recorded.len(), 3);
}

#[test]
fn english_word_yields_to_a_chinese_word_the_user_keeps_choosing() {
    let dictionary = Dictionary::parse("可以\tke yi\t9000\n客运\tke yun\t100\n").unwrap();
    let mut engine = Engine::new(dictionary)
        .with_english(WordList::parse("key\n").unwrap())
        .with_learner(Box::new(CountingLearner::new()));
    let first_two = |engine: &Engine| {
        let all = texts_of(engine);
        (all[0].clone(), all[1].clone())
    };
    let pick = |engine: &mut Engine, text: &str| {
        engine.set_input("key");
        let candidate = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .find(|c| c.text == text)
            .unwrap();
        engine.commit(&candidate);
    };
    // 末尾落单一个字母、拼音不像话：冷启动英文词在前
    engine.set_input("key");
    assert_eq!(first_two(&engine), ("key".into(), "可以".into()));
    // 这段字母下选过一次 可以：中文在前，英文退到第二
    pick(&mut engine, "可以");
    engine.set_input("key");
    assert_eq!(first_two(&engine), ("可以".into(), "key".into()));
    // 之后选英文词的次数反超：英文回到第一
    pick(&mut engine, "key");
    pick(&mut engine, "key");
    engine.set_input("key");
    assert_eq!(first_two(&engine), ("key".into(), "可以".into()));
}

#[test]
fn hyphen_turns_the_buffer_into_a_raw_english_segment() {
    let mut engine = engine();
    engine.set_input("no");
    assert!(!engine.raw_mode());
    engine.push('-');
    assert!(engine.raw_mode());
    engine.push('w');
    engine.push('a');
    engine.push('y');
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items.len(), 1);
    assert_eq!(query.candidates.items[0].text, "no-way");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::English);
    assert_eq!(query.tail, "no-way");
    let raw = query.candidates.items[0].clone();
    assert_eq!(engine.commit(&raw), "no-way");
    assert!(engine.composition().is_empty());
}

#[test]
fn english_completions_appear_when_pinyin_is_unlikely() {
    let words = WordList::parse(
            "company\tcompany\t900\ncompare\tcompare\t500\ncompass\tcompass\t300\ncomma\tcomma\t100\nxian\txian\t50\nxiangkai\txiangkai\t10\n",
        )
        .unwrap();
    let mut engine = engine().with_english(words);
    // compa 切成 co'm'pa，不像拼音：补全排最前，最多三条、按词频
    engine.set_input("compa");
    let all = texts_of(&engine);
    assert_eq!(&all[..3], ["company", "compare", "compass"]);
    // xian 是干净的拼音：只有精确词 xian，不补全
    engine.set_input("xian");
    let all = texts_of(&engine);
    assert_eq!(all.iter().filter(|t| t.starts_with("xian")).count(), 1);
    // 太短的前缀不补全
    engine.set_input("co");
    assert!(!texts_of(&engine).contains(&"company".to_owned()));
    // 第一个字母就切不动的（i 不是任何音节的开头）也要出补全
    engine.set_input("impo");
    assert!(engine.query().is_err());
    let words = WordList::parse("important\timportant\t900\nimport\timport\t800\n").unwrap();
    let mut fresh = Engine::new(Dictionary::parse(SAMPLE).unwrap()).with_english(words);
    fresh.set_input("impo");
    assert_eq!(texts_of(&fresh), ["important", "import"]);
}

#[test]
fn english_mode_suggests_from_the_word_list_and_keeps_the_typed_text() {
    let words = WordList::parse(
        "company\tcompany\t900\ncompare\tcompare\t500\nhello\thello\t1000\nhelp\thelp\t700\n",
    )
    .unwrap();
    let mut engine = engine()
        .with_english(words)
        .with_learner(Box::new(CountingLearner::new()));
    engine.set_english_mode(true);
    assert!(engine.english_mode());
    // 大小写跟着敲的走，marked text 就是敲的字母，没有拼音切分
    engine.set_input("Comp");
    let query = engine.query().unwrap();
    assert_eq!(texts_of(&engine), ["Company", "Compare"]);
    assert_eq!(query.marked_text(), "Comp");
    assert!(query.segmentations.is_empty());
    // 数字进缓冲区也只是没候选
    engine.set_input("foo1");
    assert!(texts_of(&engine).is_empty());
    assert_eq!(engine.query().unwrap().marked_text(), "foo1");
    // 选中的词记次数，下次同样的前缀它靠前
    engine.set_input("comp");
    let compare = engine.query().unwrap().candidates.items[1].clone();
    assert_eq!(engine.commit(&compare), "compare");
    assert!(engine.composition().is_empty());
    engine.set_input("comp");
    assert_eq!(texts_of(&engine), ["compare", "company"]);
    // 拼错一个字母也有候选；回车原样上屏敲的字母
    engine.set_input("helo");
    assert_eq!(texts_of(&engine), ["hello", "help"]);
    assert_eq!(engine.take_raw(), "helo");
    // emoji 排在所有词后面，不挡上下键选词
    let table = EmojiTable::parse("help\t🆘\n").unwrap();
    let mut engine = engine.with_emoji(table);
    engine.set_english_mode(true);
    engine.set_input("helo");
    assert_eq!(texts_of(&engine), ["hello", "help", "🆘"]);
    // 离开英文模式后同一串又按拼音算
    engine.set_english_mode(false);
    engine.set_input("comp");
    assert!(!engine.query().unwrap().segmentations.is_empty());
}

#[test]
fn raw_committed_english_words_are_learned_and_come_back_as_candidates() {
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct EnglishLearner {
        words: Vec<String>,
        list: Option<WordList>,
    }
    impl Learner for EnglishLearner {
        fn record(&mut self, _candidate: &Candidate) {}
        fn weight(&self, _text: &str) -> u32 {
            0
        }
        fn learn_english(&mut self, word: &str) {
            self.words.push(word.to_owned());
            let tsv: String = self
                .words
                .iter()
                .map(|w| format!("{w}\t{w}\t1\n"))
                .collect();
            self.list = WordList::parse(&tsv).ok();
        }
        fn user_english(&self) -> Option<&WordList> {
            self.list.as_ref()
        }
    }
    let _ = Rc::new(RefCell::new(()));
    let mut engine = Engine::new(Dictionary::parse(SAMPLE).unwrap())
        .with_learner(Box::new(EnglishLearner::default()));
    // 随包词表里没有 gist：第一次只有拼音候选，回车原样上屏
    engine.set_input("gist");
    let first = engine.query().unwrap();
    assert!(
        first
            .candidates
            .items
            .iter()
            .all(|c| c.kind != CandidateKind::English)
    );
    assert_eq!(engine.take_raw(), "gist");
    // 第二次 gist 就是英文候选，而且排第一（拼音不像话）
    engine.set_input("gist");
    let second = engine.query().unwrap();
    assert_eq!(second.candidates.items[0].text, "gist");
    assert_eq!(second.candidates.items[0].kind, CandidateKind::English);
    // 能切成完整拼音的串回车不算英文词
    engine.set_input("hao");
    assert_eq!(engine.take_raw(), "hao");
    engine.set_input("hao");
    let hao = engine.query().unwrap();
    assert!(
        hao.candidates
            .items
            .iter()
            .all(|c| c.kind != CandidateKind::English)
    );
    // 英文模式下直通的词也学
    engine.set_english_mode(true);
    engine.set_input("wo");
    assert_eq!(engine.take_raw(), "wo");
    engine.set_english_mode(false);
    engine.set_input("wo");
    let wo = engine.query().unwrap();
    assert!(
        wo.candidates
            .items
            .iter()
            .any(|c| c.kind == CandidateKind::English && c.text == "wo")
    );
}

/// 句末的英文词：`kaifarust` → 开发rust 排第一，拼音行是 `kai'fa'rust`，上屏吃掉整段并把 rust 记进个人英文词表。
#[test]
fn english_word_at_the_end_of_pinyin_joins_the_sentence() {
    let words =
        WordList::parse("rust\trust\t3740\nID\tid\t4610\nto\tto\t7430\nfan\tfan\t4500\n").unwrap();
    let mut engine = engine().with_english(words);

    engine.set_input("kaifarust");
    let query = engine.query().unwrap();
    let first = query.candidates.items[0].clone();
    assert_eq!(first.text, "开发rust");
    assert_eq!(first.kind, CandidateKind::Sentence);
    assert_eq!(first.syllables, ["kai", "fa", "rust"]);
    assert_eq!(query.tail, "rust");
    assert_eq!(query.marked_text(), "kai'fa'rust");
    // 头段的词照常出（逐词上屏也行）
    assert!(query.candidates.items.iter().any(|c| c.text == "开发"));
    assert_eq!(engine.commit(&first), "开发rust");
    assert!(engine.composition().is_empty());

    // 两个字母的尾段只认缩写词：ID 行，to 不行（`kaifato` 按拼音读）
    engine.set_input("kaifaid");
    assert_eq!(engine.query().unwrap().candidates.items[0].text, "开发ID");
    engine.set_input("kaifato");
    let all: Vec<String> = engine
        .query()
        .unwrap()
        .candidates
        .items
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(!all.iter().any(|t| t.ends_with("to")), "{all:?}");

    // 尾段本身是合法拼音又不到四个字母（`fan`）：就是拼音，开饭 照旧
    engine.set_input("kaifan");
    assert_eq!(engine.query().unwrap().candidates.items[0].text, "开饭");
}

/// 尾段也是合法拼音时两种读法比分：`wodedatabase` 英文赢（拼音读法是四个散字），拼音读法排第二；
/// `womenqubeijing` 拼音赢（北京 是常用词），输了的英文读法不出。
#[test]
fn pinyin_like_english_tail_competes_with_the_plain_reading() {
    const DICT: &str = "我\two\t900000\n的\tde\t800000\n我的\two de\t500000\n大\tda\t50000\n塔\tta\t3000\n巴\tba\t3000\n瑟\tse\t500\n\
        我们\two men\t400000\n去\tqu\t300000\n北京\tbei jing\t200000\n北\tbei\t20000\n京\tjing\t10000\n";
    let words = WordList::parse("database\tdatabase\t4310\nBeijing\tbeijing\t4500\n").unwrap();
    let mut engine = Engine::new(Dictionary::parse(DICT).unwrap()).with_english(words);

    engine.set_input("wodedatabase");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我的database");
    // 拼音读法第二（末尾 se 被敲错边读成 的，散字路径本来就随便）
    assert!(query.candidates.items[1].text.starts_with("我的大塔巴"));
    assert_eq!(query.candidates.items[1].kind, CandidateKind::Sentence);
    assert_eq!(query.marked_text(), "wo'de'database");

    engine.set_input("womenqubeijing");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我们去北京");
    assert!(
        !query
            .candidates
            .items
            .iter()
            .any(|c| c.text.ends_with("Beijing"))
    );
    assert_eq!(query.marked_text(), "wo'men'qu'bei'jing");

    // 上屏英文赢了的整句：吃掉整段，英文词是最后一个词
    engine.set_input("wodedatabase");
    let mixed = engine.query().unwrap().candidates.items[0].clone();
    assert_eq!(mixed.syllables, ["wo", "de", "database"]);
    assert_eq!(engine.commit(&mixed), "我的database");
    assert!(engine.composition().is_empty());
}

/// 拼音能切成合法音节的英文词（`nice` → ni ce、`he` → he）：冷启动英文排第二（被整句挤到第三），
/// 用户多选几次后英文排第一。去掉 `chinese_first` 开关后靠用户选择次数提升，不再被「拼音像不像话」卡死。
#[test]
fn english_word_that_is_also_valid_pinyin_rises_with_user_choices() {
    let dictionary = Dictionary::parse("你	ni	9000\n测	ce	8000\n呢	ne	3000\n").unwrap();
    let mut engine = Engine::new(dictionary)
        .with_english(WordList::parse("nice\n").unwrap())
        .with_learner(Box::new(CountingLearner::new()));
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    let first = |engine: &Engine| texts_of(engine).into_iter().next().unwrap();
    let pick = |engine: &mut Engine, text: &str| {
        engine.set_input("nice");
        let candidate = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .find(|c| c.text == text)
            .unwrap();
        engine.commit(&candidate);
    };
    // 冷启动：ni ce 是合法拼音，整句 你测 在前，nice 不是第一
    engine.set_input("nice");
    assert_ne!(first(&engine), "nice");
    assert!(texts_of(&engine).iter().any(|t| t == "nice"));
    // 选 nice 几次后它排第一
    pick(&mut engine, "nice");
    pick(&mut engine, "nice");
    engine.set_input("nice");
    assert_eq!(first(&engine), "nice");
}

/// 句首英文词（`luayuyjhcxtma` → lua语言好学吗）：英文词在整段开头，后面接完整双拼。
/// 双拼下每个汉字固定两键，`lua` 不会读成 `lu'a`，只能是英文词。
#[test]
fn shuangpin_english_word_at_the_start_joins_the_sentence() {
    let dictionary = Dictionary::parse(
        "语	yu	9000\n言	yan	9000\n好	hao	9000\n学	xue	9000\n吗	ma	9000\n",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("lua\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("luayuyjhcxtma");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "lua语言好学吗");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::Sentence);
    assert_eq!(engine.commit(&query.candidates.items[0]), "lua语言好学吗");
    assert!(engine.composition().is_empty());
}

/// 句中英文词（`wozddebugvege` → 我在debug这个）：英文词夹在两段双拼之间，前后都要能完整切分。
#[test]
fn shuangpin_english_word_in_the_middle_joins_the_sentence() {
    let dictionary = Dictionary::parse(
        "我	wo	9000\n在	zai	9000\n这	zhe	9000\n个	ge	9000\n",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("debug\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("wozddebugvege");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我在debug这个");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::Sentence);
    assert_eq!(engine.commit(&query.candidates.items[0]), "我在debug这个");
    assert!(engine.composition().is_empty());
}

/// 全拼句首英文词（`githubshishenme` → github是什么）：英文词在整段开头，后面接完整拼音。
#[test]
fn fullpinyin_english_word_at_the_start_joins_the_sentence() {
    let dictionary =
        Dictionary::parse("是	shi	9000\n什	shen	9000\n么	me	9000\n").unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("github\n").unwrap());
    engine.set_input("githubshishenme");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "github是什么");
    assert_eq!(query.candidates.items[0].kind, CandidateKind::Sentence);
    assert_eq!(engine.commit(&query.candidates.items[0]), "github是什么");
    assert!(engine.composition().is_empty());
}

/// 英文切法排第一时，拼音整句也出（排第二）：`woxlxtrust` → 我想学rust 第一、我想学如 第二。
/// 之前 `competes=false`（英文词不像拼音）时拼音整句不出，现在两种切法都给。
#[test]
fn english_tail_wins_but_plain_sentence_still_appears() {
    let dictionary =
        Dictionary::parse("我	wo	9000\n想	xiang	9000\n学	xue	9000\n如	ru	9000\n").unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("rust\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("woxlxtrust");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我想学rust");
    assert_eq!(query.candidates.items[1].text, "我想学如");
}

/// 句中英文词也像拼音（`competes=true`）且拼音整句更通顺时，英文切法不出：
/// `zvjibfdeyrzejquibungiidc`（最基本的原则就是不能吃到）里 `bf`=本 也是英文词（男朋友），
/// 但「最基本的原则就是不能吃到」比「最基bf的原则就是不能吃到」通顺，英文切法不出。
/// 关键是 `mixed_beats_plain` 要把后拼音段的分数算进去，否则头段「最基」单独分高会误判英文赢。
#[test]
fn mid_english_word_that_loses_to_plain_does_not_appear() {
    let dictionary = Dictionary::parse(
        "最	zui	9000\n基	ji	9000\n本	ben	9000\n的	de	9000\n原	yuan	9000\n则	ze	9000\n就	jiu	9000\n是	shi	9000\n不	bu	9000\n能	neng	9000\n吃	chi	9000\n到	dao	9000\n",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary).with_english(WordList::parse("bf\n").unwrap());
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("zvjibfdeyrzejquibungiidc");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "最基本的原则就是不能吃到");
    assert!(!query
        .candidates
        .items
        .iter()
        .any(|c| c.text.contains("bf")));
}

/// 用户选过英文词多次后，中英混输里英文切法排第一：`fwihnice` → 非常nice。
/// `nice` 双拼 = `ni'ce`（你侧），`competes=true`，冷启动时 `mixed_beats_plain` 判拼音赢；
/// 但用户选过 `nice` 多次后 `mixed_beats_plain` 里的 `english_bonus` 加分 + 不扣切换代价，英文切法赢。
#[test]
fn mid_english_word_user_chose_often_ranks_first() {
    let dictionary =
        Dictionary::parse("非	fei	9000\n常	chang	9000\n你	ni	9000\n侧	ce	9000\n").unwrap();
    let mut counts = HashMap::new();
    counts.insert("nice".to_owned(), 10);
    let mut engine = Engine::new(dictionary)
        .with_english(WordList::parse("nice	nice	5370\n").unwrap())
        .with_learner(Box::new(CountingLearner(counts, std::cell::RefCell::new(None))));
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("fwihnice");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "非常nice");
}

/// 双拼下取最长的英文词：`wodedatabase` 取 database（8 字母）不取 DE（2 字母缩写）。
/// 双拼分支原来 `return` 第一个找到的，`start=2` 先命中 `de`=`DE` 就返回，`database` 没机会。
#[test]
fn shuangpin_picks_longest_english_word_over_short_acronym() {
    let dictionary = Dictionary::parse("我	wo	9000\n的	de	9000\n达	da	100\n塔	ta	100\n巴	ba	100\n瑟	se	100\n").unwrap();
    let mut engine = Engine::new(dictionary)
        .with_english(WordList::parse("DE	de	5230\ndatabase	database	4310\n").unwrap())
        .with_learner(Box::new(CountingLearner::new()));
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("wodedatabase");
    let query = engine.query().unwrap();
    assert_eq!(query.candidates.items[0].text, "我的database");
}

/// 句首英文词本身也能解成完整双拼（`competes=true`）时仍要出候选：`schemabuyiyh` → schema不一样。
/// `schema` 六键正好解成 `sao'he'ma`，`competes=true` 必须走 `mixed_beats_plain` 比分；
/// 修复前 `head_len==0` 时 `convert("")` 失败让比分直接返回 false，句首英文词永远 `head_wins=false`、
/// 候选里出不来 `schema`。空头段应按得分 0 参与比分，而不是整体放弃。
#[test]
fn shuangpin_initial_english_word_that_also_reads_as_pinyin_appears() {
    let dictionary = Dictionary::parse(
        "不	bu	9000\n一	yi	9000\n样	yang	9000\n扫	sao	100\n喝	he	100\n吗	ma	100\n",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary)
        .with_english(WordList::parse("schema	schema	9000000\n").unwrap())
        .with_learner(Box::new(CountingLearner::new()));
    engine.set_shuangpin(Some(Scheme::Xiaohe));
    engine.set_input("schemabuyiyh");
    let query = engine.query().unwrap();
    assert!(
        query
            .candidates
            .items
            .iter()
            .any(|c| c.text.starts_with("schema")),
        "句首英文词 schema 应作为候选出现，实际候选：{:?}",
        query.candidates.items.iter().map(|c| &c.text).collect::<Vec<_>>()
    );
}

/// 英文尾段与整段拼音比分时，拼音读法按整句挑的切分来算：切分器打平时贪心取的 `zheng cen an ti` 读出 政策安提，
/// 拿它去比会让 政策anti 赢、正确的 政策难题 连候选都没有。
#[test]
fn the_pinyin_reading_competes_with_its_best_segmentation() {
    const DICT: &str = concat!(
        "政策\tzheng ce\t50000\n难题\tnan ti\t20000\n岑\tcen\t50\n安\tan\t30000\n",
        "提\tti\t30000\n政\tzheng\t3000\n"
    );
    let words = WordList::parse("anti\tanti\t6000\n").unwrap();
    let mut engine = Engine::new(Dictionary::parse(DICT).unwrap()).with_english(words);
    engine.set_input("zhengcenanti");
    let all = texts_of(&engine);
    assert_eq!(all[0], "政策难题", "{all:?}");
}
