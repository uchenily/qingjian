//! 候选生成：按模式分派查询，整句转换与词级查找，位置展开。

use super::*;

mod english_tail;
mod result;
mod snapshot;

pub(crate) use english_tail::EnglishTail;
pub use result::Query;
pub(super) use result::join_marked;
pub(super) use snapshot::QuerySnapshot;

impl Engine {
    /// 解析当前缓冲区并生成排好序的候选。**不带译文**，译文由 [`Self::annotate`] 补。
    ///
    /// 光标停在拼音中间时只按光标前的那段算候选（`ni|hao` 出 你），光标后的拼音留着，
    /// 上屏之后接着组句；见 [`Composition::scope`]。
    pub fn query(&self) -> Result<Query, ParseError> {
        self.last_rescored.set(false);
        let mut query = match self.query_inner() {
            Ok(query) => query,
            Err(error) => {
                if !self
                    .custom_phrases
                    .iter()
                    .any(|p| p.enabled && p.code == self.composition.scope())
                {
                    return Err(error);
                }
                Query::custom_only(
                    self.composition.text(),
                    self.composition.cursor(),
                    self.shuangpin.is_some(),
                    self.composition.scope(),
                    self.marked_rest(self.composition.rest()),
                )
            }
        };
        self.insert_custom_phrases(&mut query.candidates.items);
        // 给输入日志留个摘要：上屏时才知道选了什么，这里才知道看到了什么
        let pinyin = match &query.correction {
            Some(correction) => correction.segmentation.joined("'"),
            None => join_marked(&query.segmentations, &query.tail),
        };
        *self.last_query.borrow_mut() = Some(QuerySnapshot {
            scope: self.composition.scope().to_owned(),
            pinyin,
            corrected: query.correction.is_some(),
            candidates: query
                .candidates
                .items
                .iter()
                .take(QuerySnapshot::MAX_CANDIDATES)
                .map(|c| c.text.clone())
                .collect(),
            rescored: self.last_rescored.get(),
        });
        query.rescored = self.last_rescored.get();
        Ok(query)
    }

    pub(super) fn query_inner(&self) -> Result<Query, ParseError> {
        let start = Instant::now();
        let keys = self.composition.scope();
        let rest = self.marked_rest(self.composition.rest());
        if self.english_mode {
            return Ok(self.query_english(keys, rest, start));
        }
        if is_raw(keys, self.shuangpin, self.fuzzy) {
            return Ok(self.query_raw(keys, rest, start));
        }
        // 双拼先解成全拼（音节间已用 `'` 连好，切分没有歧义）；英文词要先按原始键串切，
        // 因为 rust / python 也可能恰好被双拼解码成若干音节。
        let decoded = self.decode(keys);
        let english_tail = self.split_english_tail(keys);
        // 英文切法与拼音整句都作为候选出现，`head_wins` 决定英文切法排第一还是排后面：
        // 英文词不像拼音（`rust`）直接排第一；也像拼音（`database`）时按通顺程度比分。
        // 用户选过这个英文词且次数够多时直接排第一——用户教过的比语言模型可靠
        // （`fwihnice` 选过 nice 53 次，但 `mixed_beats_plain` 的 wordfreq Zipf 与 bigram 量纲不一致，
        // `nice` 的 log 概率被估低，拼音 `你侧` 反而赢）。
        let head_wins = english_tail.as_ref().is_some_and(|t| {
            // 英文词本身能解成完整双拼（`meds`→me+ds）：与拼音整句比分。
            // 英文词本身解不动（`key` 3键、`docker` 6键）：看整段能否解成通顺拼音——
            // 能解（`keyi`→`ke'yi` 可以）要比分让拼音有机会；不能解（`ysdocker...` 的 `cker`）英文词直接赢。
            // 用户选过英文词的加分在 `mixed_beats_plain` 里算（`english_bonus` + 不扣切换代价），
            // 不在这里短路——否则 `keyijbig` 选过 `key` 后永远英文切法，哪怕「可以进城」更通顺。
            if t.competes {
                self.mixed_beats_plain(keys, t)
            } else {
                self.decode(keys).is_none_or(|d| !d.is_complete())
                    || self.mixed_beats_plain(keys, t)
            }
        });
        // `head_wins` 时拼音候选与显示按拼音段算（词级候选是拼音段的词，`marked_text` 是拼音段 + 英文词）；
        // 句末英文词按前段，句首英文词（`head_len=0`）按后段。否则按完整输入切。
        let decoded_head = english_tail.as_ref().filter(|_| head_wins).and_then(|t| {
            if t.head_len == 0 {
                self.decode(&keys[t.word_end..])
            } else {
                self.decode(&keys[..t.head_len])
            }
        });
        let query_decoded = decoded_head.as_ref().or(decoded.as_ref());
        let scope: &str = query_decoded.map_or(keys, |d| d.pinyin());
        let parsed = match (query_decoded, &english_tail) {
            (Some(d), tail) if head_wins || tail.is_none() => d
                .segmentations()
                .or_else(|_| segment_longest_prefix(keys).map(|(s, t)| (s, t.to_owned()))),
            (None, Some(tail)) if head_wins => {
                // 全拼下 `decode` 返回 None。句首英文词（`head_len=0`）按后段切，否则按前段切。
                let pinyin_segment = if tail.head_len == 0 {
                    &keys[tail.word_end..]
                } else {
                    &keys[..tail.head_len]
                };
                parser::segment(pinyin_segment).map(|s| (s, String::new()))
            }
            // 英文切法没赢（拼音更通顺）：按完整解码的全拼切分。
            (Some(d), Some(_)) => d
                .segmentations()
                .or_else(|_| segment_longest_prefix(keys).map(|(s, t)| (s, t.to_owned()))),
            _ => segment_longest_prefix(keys).map(|(s, t)| (s, t.to_owned())),
        };
        // 连第一个字母都切不动（`impor`）：拼音这边没戏，但英文词 / 补全、快捷候选还可以有
        let (segmentations, tail) = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                let mut items = Vec::new();
                self.insert_english(&mut items, true);
                self.insert_shortcuts(&mut items, keys);
                if items.is_empty() {
                    return Err(error);
                }
                return Ok(Query {
                    segmentations: Vec::new(),
                    candidates: CandidateList { items },
                    tail: keys.to_owned(),
                    text: self.composition.text().to_owned(),
                    cursor: self.composition.cursor(),
                    rest,
                    decoded_keys: self.shuangpin.is_some(),
                    typed_display: decoded.as_ref().map(|d| d.marked()),
                    correction: None,
                    rescored: false,
                    timings: Timings {
                        parse: start.elapsed(),
                        lookup: Duration::ZERO,
                        rank: Duration::ZERO,
                    },
                });
            }
        };
        // 拼音「不像话」时试拼写纠错；纠正生效则按纠正后的切分查词，原串只用来记学习与显示
        let unlikely = correction::unlikely_pinyin(segmentations.first(), &tail)
            || correction::trailing_single_letter(segmentations.first());
        let correction = if unlikely {
            self.active_correction(scope)
        } else {
            None
        };
        let (segmentations, tail): (Vec<Segmentation>, &str) = match &correction {
            Some(c) => (vec![c.segmentation.clone()], ""),
            None => (segmentations, &tail),
        };
        let parse = start.elapsed();

        let start = Instant::now();
        let mut scored = Vec::new();
        // 不同切分共享很多前缀（`zh g d o…` 的各种切法前几段一样），同一次查询里同一个模式只查一遍
        let mut memo: HashMap<String, Vec<Match<'_>>> = HashMap::new();
        for segmentation in &segmentations {
            let mut patterns = segmentation.patterns();
            let count = patterns.len();
            let last = &segmentation.syllables[count - 1];
            // 最后一个音节即使打完了也可能还没打完（`xia` 可能是 `xiang` 的前缀），按前缀查；双拼两键就是定局
            if last.complete && self.shuangpin.is_none() && parser::is_syllable_prefix(&last.text) {
                patterns[count - 1].complete = false;
            }
            // 词级候选只按敲的原样与模糊音查，敲错变体只进整句词图（它的候选从那边插进来）：
            // 词级排序把音节数对得上的排最前，敲错命中的词（`kaif` → 咖啡）会把更长的原样词挤到后面
            let expanded = self.fuzzy.expand(&patterns);
            let positions = expanded.positions();
            let abbreviated = abbreviated_count(&patterns);
            // 没有替代写法时每条命中都是敲的原音节，`penalty` 直接给 0（单字母简拼能命中几万条）
            let hits = self.lookup_all(&positions);
            scored.reserve(hits.len());
            for hit in hits {
                let full_last = last.complete
                    && hit.syllables().nth(count - 1) == Some(patterns[count - 1].text);
                scored.push(Scored {
                    hit,
                    full_last,
                    coverage: segmentation.letters(),
                    abbreviated,
                    weight: self.learner.weight(hit.text),
                    penalty: expanded.penalty(hit.syllables()),
                });
            }
            // 输入的前缀也出候选（`kaifazhe` → 开发、开），否则长句没法逐词上屏。
            // 只收音节数正好等于前缀长度的词，更长的词会与输入后面的音节冲突。
            // 前缀不含最后一个位置，因此可复用上面的扩展结果。
            for prefix_len in (1..count).rev() {
                let prefix = &patterns[..prefix_len];
                let prefix_letters: usize = prefix.iter().map(|p| p.text.len()).sum();
                let hits = memo
                    .entry(pattern_key(prefix))
                    .or_insert_with(|| self.lookup_exact_all(&positions[..prefix_len]));
                let abbreviated = abbreviated_count(prefix);
                for hit in hits.iter().copied() {
                    scored.push(Scored {
                        // 对整个输入来说它不是精确命中，只是覆盖了前面一部分
                        hit: Match {
                            exact: false,
                            ..hit
                        },
                        full_last: true,
                        coverage: prefix_letters,
                        abbreviated,
                        weight: self.learner.weight(hit.text),
                        penalty: expanded.penalty(hit.syllables()),
                    });
                }
            }
        }
        let lookup = start.elapsed();

        let start = Instant::now();
        // 再往后翻也翻不到的候选不必再造：单字母简拼能命中两万个词，排完序只留前面这些。
        // 同输入串（候选覆盖的那段字母）下选过的优先；上下文是上一个上屏的词（句首为 None）：
        // `ba` 在「做了」后面出 吧、句首出 把
        let log_total = (self.total_frequency() as f64).max(1.0).ln();
        let letters = choice_key(scope, scope.len());
        ranking::rank(&mut scored, MAX_CANDIDATES, |item| {
            let hit = &item.hit;
            // 纠错生效时覆盖的是纠正后的字母，换算回原串再查「这个输入串下选过什么」
            let covered = correction
                .as_ref()
                .map_or(item.coverage, |c| c.edit.to_original(item.coverage));
            let choice = letters
                .get(..covered)
                .map_or(0, |input| {
                    if self.learner.is_last_choice(input, hit.text) {
                        u32::MAX
                    } else {
                        self.learner.choice_weight(input, hit.text)
                    }
                });
            let log_prob = sentence::transition_log_prob(
                &*self.language_model,
                self.personal(),
                self.chain.context(),
                hit.text,
                sentence::fallback_log_prob(hit.frequency, log_total),
            );
            (choice, log_prob)
        });
        let mut items: Vec<Candidate> = scored
            .into_iter()
            .map(|s| Candidate {
                text: s.hit.text.to_owned(),
                kind: CandidateKind::Chinese,
                syllables: s.hit.syllables().map(str::to_owned).collect(),
                reading: None,
                translation: None,
            })
            .collect();
        // 英文词先进，整句排在开头的英文后面；用户选英文词多了它排第一，否则整句占第一
        self.insert_english(&mut items, unlikely);
        self.insert_sentence(
            &mut items,
            &segmentations,
            correction.is_none(),
            english_tail.as_ref().filter(|_| correction.is_none()),
            head_wins,
        );
        // 快捷候选按敲的键认（`rq` 日期），双拼下也是
        self.insert_shortcuts(&mut items, keys);
        self.insert_emoji(&mut items);
        let rank = start.elapsed();

        // `head_wins` 时显示按头段算：`marked_text` 是头段拼音 + 英文词（`wo'xiang'xue'hao'rust`）。
        let tail = english_tail
            .as_ref()
            .filter(|_| head_wins)
            .map_or(tail, |t| &keys[t.head_len..]);
        // 双拼 + 英文尾段且英文切法赢时，整段 decode 会把英文词拆坏（`ysdocker...` → `yong'duo'cker...`），
        // 按英文尾段的拆分分别 decode 头段、后段，英文词原样夹中间：`yong'docker'bu'shu'hen'fang'bian`。
        // 英文切法没赢（`keyi`→`ke'yi` 可以更通顺）时走整段 decode，preedit 是 `ke'yi`。
        // 全拼的 `marked` 不带音节分隔（`kaifa` 而非 `kai'fa`），交给 `join_marked` 处理，所以全拼时给 `None`。
        let typed_display = if self.shuangpin.is_some() {
            if let Some(t) = english_tail.filter(|_| head_wins) {
                let head = self.decode(&keys[..t.head_len]).map(|d| d.pinyin().to_owned()).unwrap_or_default();
                let suffix = self.decode(&keys[t.word_end..]).map(|d| d.pinyin().to_owned()).unwrap_or_default();
                let mut s = String::new();
                if !head.is_empty() {
                    s.push_str(&head);
                }
                if !t.word.is_empty() {
                    if !s.is_empty() {
                        s.push('\'');
                    }
                    s.push_str(&t.word);
                }
                if !suffix.is_empty() {
                    if !s.is_empty() {
                        s.push('\'');
                    }
                    s.push_str(&suffix);
                }
                Some(s)
            } else {
                decoded.as_ref().map(|d| d.marked())
            }
        } else {
            None
        };
        Ok(Query {
            segmentations,
            candidates: CandidateList { items },
            tail: tail.to_owned(),
            text: self.composition.text().to_owned(),
            cursor: self.composition.cursor(),
            rest,
            decoded_keys: self.shuangpin.is_some(),
            typed_display,
            correction,
            rescored: false,
            timings: Timings {
                parse,
                lookup,
                rank,
            },
        })
    }

    /// 英文直输段：唯一候选就是原文（`no-way`），空格 / 回车都上屏它；preedit 原样显示。
    pub(super) fn query_raw(&self, scope: &str, rest: String, start: Instant) -> Query {
        let items = vec![Candidate {
            text: scope.to_owned(),
            kind: CandidateKind::English,
            syllables: Vec::new(),
            reading: None,
            translation: None,
        }];
        Query {
            segmentations: Vec::new(),
            candidates: CandidateList { items },
            tail: scope.to_owned(),
            text: self.composition.text().to_owned(),
            cursor: self.composition.cursor(),
            rest,
            decoded_keys: self.shuangpin.is_some(),
            typed_display: None,
            correction: None,
            rescored: false,
            timings: Timings {
                parse: Duration::ZERO,
                lookup: Duration::ZERO,
                rank: start.elapsed(),
            },
        }
    }

    /// 英文模式：敲的字母原样显示，候选是英文词表的精确词、前缀补全与拼错纠正（见 [`english::suggest`]），
    /// 词表没装就没有候选。emoji 照配，但排在所有词后面：选词靠上下键，emoji 夹在词中间会挡路。
    pub(super) fn query_english(&self, scope: &str, rest: String, start: Instant) -> Query {
        let mut items: Vec<Candidate> = english::suggest(
            &self.english_lists(),
            scope,
            |text| self.learner.weight(text),
            ENGLISH_MODE_CANDIDATES,
        )
        .into_iter()
        .map(|text| Candidate {
            text,
            kind: CandidateKind::English,
            syllables: Vec::new(),
            reading: None,
            translation: None,
        })
        .collect();
        self.insert_emoji(&mut items);
        items.sort_by_key(|c| c.kind == CandidateKind::Emoji);
        Query {
            segmentations: Vec::new(),
            candidates: CandidateList { items },
            tail: scope.to_owned(),
            text: self.composition.text().to_owned(),
            cursor: self.composition.cursor(),
            rest,
            decoded_keys: self.shuangpin.is_some(),
            typed_display: None,
            correction: None,
            rescored: false,
            timings: Timings {
                parse: Duration::ZERO,
                lookup: Duration::ZERO,
                rank: start.elapsed(),
            },
        }
    }

    /// 整句按哪种切分转：切分器只按结构排序（音节少、完整的在前），打平时靠贪心，`shangou` 排在前面的是 `shang ou`。
    /// 打平的几种（音节数与不完整音节数都与第一种相同）各转一遍，取路径分最高的，分数相同时留排在前面的。
    pub(in crate::engine) fn sentence_segmentation<'s>(
        &self,
        segmentations: &'s [Segmentation],
        typos: bool,
    ) -> Option<&'s Segmentation> {
        let first = segmentations.first()?;
        let tied = |s: &&Segmentation| {
            s.syllables.len() == first.syllables.len()
                && s.incomplete_count() == first.incomplete_count()
        };
        let mut best = (f64::NEG_INFINITY, first);
        for segmentation in segmentations
            .iter()
            .take_while(tied)
            .take(TIED_SEGMENTATIONS)
        {
            let score = self
                .convert_sentence(&segmentation.patterns(), typos)
                .filter(|conversion| !conversion.has_placeholder())
                .map_or(f64::NEG_INFINITY, |conversion| conversion.score);
            if score > best.0 {
                best = (score, segmentation);
            }
        }
        Some(best.1)
    }

    /// 整句候选。没有英文尾段时是整段拼音的转换（[`Self::plain_sentence`]），排在开头的英文候选之后。
    /// 有英文尾段且英文读法胜出（`head_wins`）时，头段的转换加上那个词排第一（`woxiangxuehaorust` → 我想学好rust），
    /// 整段也能读成拼音的再把拼音读法的整句放在第二；英文读法输了就不出（`diaoyong` 不出 掉Yong），
    /// 免得把真正要的候选往后挤。
    /// `typos` 为假时词图里不加敲错边（整段一处编辑的纠错已经生效，不在纠正后的拼音上再猜第二处）。
    pub(super) fn insert_sentence(
        &self,
        items: &mut Vec<Candidate>,
        segmentations: &[Segmentation],
        typos: bool,
        english_tail: Option<&EnglishTail>,
        head_wins: bool,
    ) {
        let Some(best) = self.sentence_segmentation(segmentations, typos) else {
            return;
        };
        let keys = self.composition.scope();
        // `head_wins` 时 `segmentations` 是头段切分，拼音整句要按完整输入重新切分生成
        // （`woxiangxuehaorust` 的拼音整句是 我想学好如石头，不是头段的 我想学好）。
        // 整段（或头段）能分出多种切分时也按整句得分挑，不是贪心取第一种。
        let full_segmentation = |text: &str| {
            let decoded = self.decode(text)?;
            let segmentations = decoded.segmentations().ok()?.0;
            self.sentence_segmentation(&segmentations, typos).cloned()
        };
        let plain = if head_wins && english_tail.is_some() {
            // 英文切法排第一时，拼音整句按完整输入切分排第二。
            full_segmentation(keys)
                .and_then(|full| self.plain_sentence(items, &full, typos))
        } else {
            self.plain_sentence(items, best, typos)
        };
        // 英文切法（头拼音 + 英文词 [+ 后拼音]）作为额外候选：`woxiangxuehaorust` → 我想学好rust。
        // 只在英文读法更通顺（`head_wins`）时生成；拼音碾压时不出（`womenqubeijing` 不出 我们去Beijing）。
        let mixed = if head_wins {
            english_tail.and_then(|tail| self.mixed_sentence(tail, typos))
        } else {
            None
        };
        // 让模型直接按按键生成几条候选：词图的 Viterbi top-k 可能根本不含正确读法
        // （`bushuhenfangbian` 的前 6 条全是「不是很X」，没有「部署很方便」），生成路径不受词图限制。
        // 双拼下先把键串解成全拼再喂模型：模型训练时见的是全拼字母。双拼+英文混输时按 `split_english_tail`
        // 的拆分把头段、后段分别解成全拼，英文词原样夹在中间——这正是模型见过的形态。
        let gen_keys: Option<String> = if keys.len() >= 6 {
            // 头段全拼 + 英文词 + 后段全拼（英文段不解码，原样保留）
            // 只在英文切法赢（`head_wins`）时按英文尾段拆分；拼音更通顺时整段解码成全拼。
            // 全拼 `decode` 返回自身，双拼按方案解码成全拼——统一走 `decode`。
            let tail = english_tail.filter(|_| head_wins);
            // 无英文尾段时整段当头段解码成全拼；有尾段时头段是英文词之前的部分
            let head_len = tail.map(|t| t.head_len).unwrap_or(keys.len());
            let head = &keys[..head_len];
            let word_end = tail.map(|t| t.word_end).unwrap_or(keys.len());
            let word = tail.map(|t| t.word.as_str()).unwrap_or("");
            let suffix = &keys[word_end..];
            let head_pinyin = if head.is_empty() {
                String::new()
            } else {
                self.decode(head).map(|d| d.pinyin().replace(['\'', '"'], "")).unwrap_or_else(|| head.to_owned())
            };
            let suffix_pinyin = if suffix.is_empty() {
                String::new()
            } else {
                self.decode(suffix).map(|d| d.pinyin().replace(['\'', '"'], "")).unwrap_or_else(|| suffix.to_owned())
            };
            let gk = format!("{head_pinyin}{word}{suffix_pinyin}");
            if gk.bytes().all(|b| b.is_ascii_alphabetic()) {
                Some(gk)
            } else {
                None
            }
        } else {
            None
        };
        let mut generated: Vec<Candidate> = if let Some(gk) = &gen_keys {
            let generated_texts = self.generated_sentences(gk);
            generated_texts.into_iter()
                .filter(|t| t.chars().any(sentence::is_han))
                .map(|text| Candidate {
                    text,
                    kind: CandidateKind::Generated,
                    syllables: Vec::new(),
                    reading: None,
                    translation: None,
                })
                .collect()
        } else {
            Vec::new()
        };
        // 最近选过的生成候选排最前：`record_choice` 记的输入是全拼（`whole_scope` 双拼下用 `decoded.pinyin()`），
        // 和 `gen_keys` 一致，直接查。
        if let Some(gk) = gen_keys.as_deref()
            && let Some(idx) = generated.iter().position(|c| self.learner.is_last_choice(gk, &c.text))
            && idx != 0
        {
            generated.swap(0, idx);
        }
        match (mixed, plain) {
            (Some(mixed), Some(plain)) => {
                // 英文切法更通顺：排第一，拼音整句排第二。
                let mixed_text = mixed.text.clone();
                let plain_text = plain.text.clone();
                items.insert(0, mixed);
                let position = items.len().min(1);
                items.insert(position, plain);
                // 生成候选的第一条排混输前面（模型可能给出更通顺的整句，如 用docker部署很方便），
                // 其余排拼音整句后面。
                if !generated.is_empty() {
                    let mut iter = generated.into_iter();
                    let first = iter.next().unwrap();
                    if first.text != mixed_text {
                        items.insert(0, first);
                    }
                    for cand in iter.rev() {
                        if cand.text != plain_text {
                            items.insert(position + 1, cand);
                        }
                    }
                }
            }
            (Some(mixed), None) => {
                let mixed_text = mixed.text.clone();
                items.insert(0, mixed);
                if !generated.is_empty() {
                    let mut iter = generated.into_iter();
                    let first = iter.next().unwrap();
                    if first.text != mixed_text {
                        items.insert(0, first);
                    }
                    for cand in iter.rev() {
                        items.insert(1, cand);
                    }
                }
            }
            (None, Some(plain)) => {
                let position = leading_english(items);
                let plain_text = plain.text.clone();
                items.insert(position, plain);
                // 生成候选的第一条（模型最看好的）排在词图整句前面；其余排后面。
                // 词图的 Viterbi top-k 可能不含正确读法（`bushuhenfangbian` 全是「不是很X」），
                // 生成路径不受词图限制，给它一个超过词图整句的机会。
                if !generated.is_empty() {
                    let mut iter = generated.into_iter();
                    let first = iter.next().unwrap();
                    if first.text != plain_text {
                        items.insert(position, first);
                    }
                    for cand in iter.rev() {
                        if cand.text != plain_text {
                            items.insert(position + 1, cand);
                        }
                    }
                }
            }
            (None, None) => {
                let position = leading_english(items);
                for cand in generated.into_iter().rev() {
                    items.insert(position, cand);
                }
            }
        }
        // 最近选过的候选总排第一：不管是词级、整句还是生成候选，`record_choice` 记的输入是全拼
        // （`choice_key(decoded.pinyin())`），这里同样用解码后的全拼查。
        if let Some(decoded) = self.decode(keys)
            && let Some(idx) = items
                .iter()
                .position(|c| self.learner.is_last_choice(&choice_key(decoded.pinyin(), decoded.pinyin().len()), &c.text))
            && idx != 0
        {
            let cand = items.remove(idx);
            items.insert(0, cand);
        }
    }

    /// 整段拼音的整句候选：最优切分至少两个音节、且最优路径不止一个词时才有（空格上屏的就是它）。
    /// 整段本身就是词库里的词时不重复；有音节没转成字的不算句子。
    /// 词级候选里已有同文本同读音的候选时不出（那条留在词级排序给它的位置），同文本不同读音的从 `items` 里去掉。
    pub(super) fn plain_sentence(
        &self,
        items: &mut Vec<Candidate>,
        best: &Segmentation,
        typos: bool,
    ) -> Option<Candidate> {
        if best.syllables.len() < 2 {
            return None;
        }
        let mut conversion = self.convert_sentence(&best.patterns(), typos)?;
        // 不按原样读的路径（敲错边 / 模糊音）不许压过「敲的拼音本身就是一个词」：`jineng` 按 `jin eng` 切时
        // 词图里没有 技能，敲错边读出 近藤；`ceshi` 读出 的是。词级候选里有音节正好拼成整段输入的词时退回原样的路径
        if conversion.altered() {
            let letters = best.joined("");
            let spelled_exactly = items
                .iter()
                .any(|c| c.kind == CandidateKind::Chinese && c.syllables.concat() == letters);
            if spelled_exactly {
                conversion = self.convert_sentence(&best.patterns(), false)?;
            }
        }
        if conversion.has_placeholder() {
            return None;
        }
        // 整段本来就是一个词时不出整句；但路径靠敲错变体把整段读成的一个词（`meiganxi` → 没关系）是噪声信道的判断，
        // 词级查询按原样查不到它，作为普通词候选插到最前。只读了一部分（末尾没打完的音节没算进去）的不插
        let kind = if conversion.word_count() >= 2 {
            CandidateKind::Sentence
        } else if conversion.altered() && conversion.syllables.len() == best.syllables.len() {
            CandidateKind::Chinese
        } else {
            return None;
        };
        // 词级候选里已经有同样的文本：读音也相同就是同一个候选，不重复插、词留在词级排序给它的位置
        //（先是 / 有的 这种整句恰好拼成一个词的，词级排序更可信）；读音不同的是按别的读音对上的词
        //（云端学来的错读音用户词 `我的 wo di` 靠敲错变体对上 `wode`），那条不是这个候选，去掉它，整句以正确读音顶上
        if let Some(index) = items.iter().position(|c| c.text == conversion.text) {
            if items[index].syllables == conversion.syllables {
                return None;
            }
            items.remove(index);
        }
        Some(Candidate {
            text: conversion.text,
            kind,
            syllables: conversion.syllables,
            reading: None,
            translation: None,
        })
    }

    /// 跑一次整句转换：主词库 + 用户词（含模糊音与敲错写法，命中的按代价扣分），静态语言模型与个人 n-gram 插值，用户选择次数加分。
    /// `typos` 为假时不加敲错边。
    pub(super) fn convert_sentence(
        &self,
        patterns: &[qingjian_dictionary::SyllablePattern<'_>],
        typos: bool,
    ) -> Option<Conversion> {
        self.convert_sentence_with(patterns, typos, false)
    }

    /// 同 [`Self::convert_sentence`]，`whole` 为真时末尾单字母也读（[`sentence::convert_whole`]），只给比分用。
    /// **不参与神经重打分**：这是「要不要切英文尾段」的结构性判断，该用静态语言模型比；神经分只重排最终展示给用户的候选顺序，
    /// 不该影响切分结构（否则短头段 + 英文词的神经分量纲与长整段不同，会扭曲比分，把 `小问题不用担心` 错切成 `小问题 + buys + 担心`）。
    pub(super) fn convert_sentence_static(
        &self,
        patterns: &[qingjian_dictionary::SyllablePattern<'_>],
        whole: bool,
    ) -> Option<Conversion> {
        let dictionaries = self.all_dictionaries();
        let expanded = self.expand_positions(patterns, true);
        let paths = sentence::convert_paths(
            &dictionaries,
            &expanded.positions(),
            whole,
            1,
            &*self.language_model,
            self.personal(),
            |text| self.learner.weight(text),
            |index, syllable| expanded.cost(index, syllable),
            &mut self.span_cache.borrow_mut(),
        );
        paths.into_iter().next()
    }

    /// 同 [`Self::convert_sentence`]，`whole` 为真时末尾单字母也读（[`sentence::convert_whole`]），只给比分用。
    /// 接了神经重打分器时取前 [`RESCORE_PATHS`] 条路径，按「路径分 + λ·(神经分 − 静态分)」重排（[`Self::rescore_paths`]）：
    /// 神经分替换的是静态二元模型那部分判断，个人 n-gram 插值、用户加分、敲错代价原样保留，尺度也不变（纠错代价等常数照旧适用）。
    /// 返回重排后的第一条（`score` 换成重排后的分，好与别的读法比）；只有一条路径或模型还没给分时原样返回。
    pub(super) fn convert_sentence_with(
        &self,
        patterns: &[qingjian_dictionary::SyllablePattern<'_>],
        typos: bool,
        whole: bool,
    ) -> Option<Conversion> {
        let dictionaries = self.all_dictionaries();
        let expanded = self.expand_positions(patterns, typos);
        let k = if self.has_sentence_scorer() {
            RESCORE_PATHS
        } else {
            1
        };
        let mut paths = sentence::convert_paths(
            &dictionaries,
            &expanded.positions(),
            whole,
            k,
            &*self.language_model,
            self.personal(),
            |text| self.learner.weight(text),
            |index, syllable| expanded.cost(index, syllable),
            &mut self.span_cache.borrow_mut(),
        );
        // 与最优路径差得太远的不参与：那种差距多半是个人 n-gram 拉开的
        if paths.len() > 1 {
            let floor = paths[0].score - self.neural_margin;
            paths.retain(|p| p.score >= floor);
            // 条件是这批路径共同解释的那段按键（音节文本），不是整个作用域
            let keys: String = patterns.iter().map(|p| p.text).collect();
            self.rescore_paths(&mut paths, &keys);
        }
        paths.into_iter().next()
    }

    /// 每个位置的写法：敲的原样、模糊音，再加音节级敲错变体（`correction::typo`）当带代价的边，
    /// 代价按类别定、按个人敲错表打折。太短的输入（不到 [`correction::MIN_LETTERS`]）、双拼、非末尾带简拼的切分不加敲错变体：
    /// 短串一处编辑几乎总能凑出别的词，双拼敲错一键换掉的是整个声母 / 韵母。不完整的位置（简拼、前缀）本来就按前缀查，不加。
    pub(super) fn expand_positions(
        &self,
        patterns: &[qingjian_dictionary::SyllablePattern<'_>],
        typos: bool,
    ) -> Expanded {
        let mut expanded = self.fuzzy.expand(patterns);
        if !typos {
            return expanded;
        }
        let letters: usize = patterns.iter().map(|p| p.text.len()).sum();
        // 非末尾有简拼 / 残缺音节的切分（`kai f a`）本来就不是用户敲的原话，不在它上面再猜敲错
        let inner_abbreviated = patterns
            .iter()
            .take(patterns.len().saturating_sub(1))
            .any(|p| !p.complete);
        if self.shuangpin.is_some() || letters < correction::MIN_LETTERS || inner_abbreviated {
            return expanded;
        }
        for (index, pattern) in patterns.iter().enumerate() {
            if !pattern.complete {
                continue;
            }
            for (text, kind) in typo::variants(pattern.text) {
                let accepted = self.learner.typo_count(pattern.text, text);
                expanded.push_alternative(index, text, self.typo_costs.typo_cost(*kind, accepted));
            }
        }
        expanded
    }

    /// 主词库与用户词一起查（每个位置多种写法）。用户词是用户自己选过的，排序上靠 weight 自然靠前。
    pub(super) fn lookup_all(
        &self,
        positions: &[Vec<qingjian_dictionary::SyllablePattern<'_>>],
    ) -> Vec<Match<'_>> {
        let mut hits = self.dictionary.lookup_pattern_alt(positions);
        for dictionary in self.all_dictionaries().into_iter().skip(1) {
            hits.extend(dictionary.lookup_pattern_alt(positions));
        }
        hits
    }

    /// 只要音节数正好等于位置数的词，主词库与用户词一起查。
    pub(super) fn lookup_exact_all(
        &self,
        positions: &[Vec<qingjian_dictionary::SyllablePattern<'_>>],
    ) -> Vec<Match<'_>> {
        let mut hits = self.dictionary.lookup_exact_alt(positions);
        for dictionary in self.all_dictionaries().into_iter().skip(1) {
            hits.extend(dictionary.lookup_exact_alt(positions));
        }
        hits
    }
}

/// 排在开头的英文候选有几条（整段是英文词、不像拼音带出的英文补全）：整句插在它们后面。
fn leading_english(items: &[Candidate]) -> usize {
    items
        .iter()
        .take_while(|c| c.kind == CandidateKind::English)
        .count()
}
