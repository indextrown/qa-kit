//! 파이썬 `difflib`의 `SequenceMatcher.ratio`와 `get_close_matches` (글자 단위, 버리는 글자 없음).
//! 실패 제안(`suggest_targets`)과 비슷한 ID 안내가 파이썬과 같은 점수 · 순서를 내야 해서 그대로 옮겨요.

use std::collections::HashMap;

/// `SequenceMatcher(None, a, b).ratio()`.
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * matches(&a, &b) as f64 / total as f64
}

/// `b2j`: 글자 → b에서의 자리들. b가 200글자 이상이면 흔한 글자(1% + 1번 넘게 나옴)를 빼요(autojunk).
fn b2j(b: &[char]) -> (HashMap<char, Vec<usize>>, Vec<char>) {
    let mut map: HashMap<char, Vec<usize>> = HashMap::new();
    for (i, c) in b.iter().enumerate() {
        map.entry(*c).or_default().push(i);
    }
    let mut popular = Vec::new();
    let n = b.len();
    if n >= 200 {
        let ntest = n / 100 + 1;
        map.retain(|c, idxs| {
            if idxs.len() > ntest {
                popular.push(*c);
                false
            } else {
                true
            }
        });
    }
    (map, popular)
}

fn longest(
    a: &[char],
    b: &[char],
    map: &HashMap<char, Vec<usize>>,
    (alo, ahi, blo, bhi): (usize, usize, usize, usize),
) -> (usize, usize, usize) {
    let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0usize);
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for (i, c) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut next: HashMap<usize, usize> = HashMap::new();
        if let Some(js) = map.get(c) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = if j == 0 {
                    1
                } else {
                    j2len.get(&(j - 1)).copied().unwrap_or(0) + 1
                };
                next.insert(j, k);
                if k > bestsize {
                    besti = i + 1 - k;
                    bestj = j + 1 - k;
                    bestsize = k;
                }
            }
        }
        j2len = next;
    }
    // 버린 글자(bjunk)는 없어요. 흔한 글자로 빠진 같은 글자는 양옆으로 늘려요.
    while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
        besti -= 1;
        bestj -= 1;
        bestsize += 1;
    }
    while besti + bestsize < ahi
        && bestj + bestsize < bhi
        && a[besti + bestsize] == b[bestj + bestsize]
    {
        bestsize += 1;
    }
    (besti, bestj, bestsize)
}

fn matches(a: &[char], b: &[char]) -> usize {
    let (map, _) = b2j(b);
    let mut queue = vec![(0, a.len(), 0, b.len())];
    let mut total = 0;
    while let Some(q) = queue.pop() {
        let (alo, ahi, blo, bhi) = q;
        let (i, j, k) = longest(a, b, &map, q);
        if k > 0 {
            total += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    total
}

/// `get_close_matches(word, possibilities, n, cutoff)`: 점수가 높은 순, 같으면 글자가 큰 순이에요.
pub fn get_close_matches<S: AsRef<str>>(
    word: &str,
    possibilities: impl IntoIterator<Item = S>,
    n: usize,
    cutoff: f64,
) -> Vec<String> {
    let mut scored: Vec<(f64, String)> = possibilities
        .into_iter()
        .filter_map(|x| {
            let x = x.as_ref();
            let r = ratio(x, word);
            (r >= cutoff).then(|| (r, x.to_string()))
        })
        .collect();
    scored.sort_by(|p, q| q.0.total_cmp(&p.0).then_with(|| q.1.cmp(&p.1)));
    scored.into_iter().take(n).map(|(_, x)| x).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_matches_python() {
        // python3 -c "import difflib; print(difflib.SequenceMatcher(None,'abcd','bcde').ratio())" → 0.75
        assert_eq!(ratio("abcd", "bcde"), 0.75);
        assert_eq!(ratio("", ""), 1.0);
        // 'titlelable' vs 'titlelabel' → 0.9
        assert_eq!(ratio("titlelable", "titlelabel"), 0.9);
    }
}
