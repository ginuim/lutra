//! Lightweight smoothed character Bigram language model for fast L1/L2 scoring.

use std::collections::HashMap;

use super::Reranker;

/// Compact character-bigram table with backoff smoothing.
pub struct NgramReranker {
    bigrams: HashMap<(char, char), f32>,
    backoff_penalty: f32,
}

impl NgramReranker {
    pub fn with_builtin() -> Self {
        let mut bigrams = HashMap::new();
        // High-frequency Chinese character transitions used as a compact offline prior.
        let pairs: &[(&str, f32)] = &[
            ("你好", -0.35),
            ("你是", -0.35),
            ("我是", -0.32),
            ("他是", -0.35),
            ("她是", -0.38),
            ("这是", -0.32),
            ("那是", -0.35),
            ("是谁", -0.25),
            ("哪位", -0.40),
            ("哪里", -0.38),
            ("哪个", -0.38),
            ("哪些", -0.40),
            ("多少", -0.36),
            ("怎么", -0.30),
            ("么样", -0.35),
            ("为什", -0.35),
            ("不是", -0.30),
            ("不会", -0.34),
            ("不能", -0.35),
            ("不要", -0.34),
            ("不知", -0.34),
            ("知道", -0.32),
            ("觉得", -0.35),
            ("认为", -0.38),
            ("希望", -0.36),
            ("应该", -0.35),
            ("喜欢", -0.36),
            ("谢谢", -0.30),
            ("感谢", -0.34),
            ("抱歉", -0.36),
            ("麻烦", -0.38),
            ("请问", -0.36),
            ("我们", -0.30),
            ("你们", -0.45),
            ("他们", -0.45),
            ("可以", -0.35),
            ("没有", -0.35),
            ("什么", -0.35),
            ("现在", -0.40),
            ("今天", -0.40),
            ("明天", -0.45),
            ("时间", -0.40),
            ("问题", -0.38),
            ("工作", -0.38),
            ("公司", -0.38),
            ("系统", -0.38),
            ("数据", -0.35),
            ("安全", -0.35),
            ("隐私", -0.38),
            ("离线", -0.38),
            ("输入", -0.35),
            ("入法", -0.35),
            ("拼音", -0.38),
            ("模型", -0.38),
            ("神经", -0.38),
            ("经网", -0.40),
            ("网络", -0.38),
            ("金融", -0.36),
            ("融机", -0.42),
            ("机构", -0.38),
            ("风控", -0.42),
            ("风险", -0.38),
            ("合规", -0.38),
            ("交易", -0.38),
            ("客户", -0.38),
            ("保险", -0.38),
            ("银行", -0.38),
            ("财务", -0.40),
            ("代码", -0.38),
            ("开发", -0.38),
            ("测试", -0.38),
            ("性能", -0.38),
            ("延迟", -0.40),
            ("小水", -0.40),
            ("水獭", -0.35),
            ("一个", -0.32),
            ("这个", -0.32),
            ("已经", -0.36),
            ("需要", -0.36),
            ("使用", -0.36),
            ("实现", -0.38),
            ("支持", -0.38),
            ("通过", -0.38),
            ("非常", -0.38),
            ("但是", -0.38),
            ("因为", -0.38),
            ("所以", -0.38),
            ("如果", -0.38),
            ("然后", -0.38),
            ("自己", -0.36),
            ("自研", -0.38),
        ];
        for (pair, logp) in pairs {
            let mut chars = pair.chars();
            if let (Some(a), Some(b)) = (chars.next(), chars.next()) {
                bigrams.insert((a, b), *logp);
            }
        }
        Self {
            bigrams,
            backoff_penalty: -2.2,
        }
    }

    pub fn insert_bigram(&mut self, prev: char, next: char, log_prob: f32) {
        self.bigrams.insert((prev, next), log_prob);
    }
}

impl Reranker for NgramReranker {
    fn name(&self) -> &'static str {
        "ngram-bigram"
    }

    fn score(&self, context: &str, candidate: &str) -> f32 {
        let mut prev = context.chars().last();
        let mut total = 0.0f32;
        let mut steps = 0usize;

        for ch in candidate.chars() {
            if let Some(p) = prev {
                let s = self
                    .bigrams
                    .get(&(p, ch))
                    .copied()
                    .unwrap_or(self.backoff_penalty);
                total += s;
                steps += 1;
            }
            prev = Some(ch);
        }

        if steps == 0 {
            0.0
        } else {
            // Length-normalized average transition log-probability.
            total / (steps as f32)
        }
    }
}
