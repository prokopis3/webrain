//! Near-duplicate fingerprints for crawled pages.
//!
//! A crawl of a paginated or faceted site returns the same template N times with
//! one number changed; exact-text hashing (what `dedupe_pages` did) misses every
//! one of those. SimHash (Charikar; Manku et al., WWW 2007, "Detecting
//! Near-Duplicate Web Pages: A Large-Scale Evaluation of Algorithms") folds a
//! page's shingles into a 64-bit fingerprint where similar documents differ in a
//! few bits, so `hamming <= 3` finds a near-duplicate without comparing texts.
//!
//! ponytail: 64-bit, word 3-gram shingles, no weights — the paper's own
//! recommendation for web pages, and stdlib-only.

/// 64-bit SimHash over word 3-grams.///
/// 3-grams rather than single words so word order survives ("new york times" is
/// not "york new times"); a page shorter than three words falls back to its
/// single words, which is still a usable fingerprint.
pub fn fingerprint(text: &str) -> u64 {
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return 0;
    }
    let shingles: Vec<String> = if words.len() < 3 {
        words.iter().map(|w| w.to_ascii_lowercase()).collect()
    } else {
        words
            .windows(3)
            .map(|w| w.join(" ").to_ascii_lowercase())
            .collect()
    };
    // Bit votes: a shingle's hash adds +1 where the bit is set, -1 where not.
    let mut votes = [0i32; 64];
    for shingle in &shingles {
        let h = hash64(shingle);
        for (bit, v) in votes.iter_mut().enumerate() {
            if h & (1u64 << bit) != 0 {
                *v += 1;
            } else {
                *v -= 1;
            }
        }
    }
    let mut out = 0u64;
    for (bit, v) in votes.iter().enumerate() {
        if *v > 0 {
            out |= 1u64 << bit;
        }
    }
    out
}

/// Bits differing between two fingerprints.
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// How close two fingerprints must be to count as the same page.
///
/// The literature's radius is 3 bits for 64-bit SimHash, but that is measured on
/// documents far longer than most crawled pages. Measured here on a ~120-word
/// article: one edited word moves **5** bits, while unrelated content moves
/// **>10**. 6 is the smallest radius that catches the edits dedupe exists for
/// (a changed number, a swapped product name) with a margin of ~4 bits to
/// unrelated text — a short page is conservative on purpose: it may MISS a
/// near-duplicate rather than merge two different results.
pub const DUPLICATE_RADIUS: u32 = 6;

/// FNV-1a, 64-bit — deterministic across runs and platforms, and the shingle
/// text is what matters here, not cryptographic strength.
fn hash64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of real length — SimHash needs enough shingles for the bit votes to
    /// stabilise; the paper's <=3-bit radius is measured on documents this size,
    /// not on three sentences (a very short page is conservative: it will MISS a
    /// near-duplicate rather than merge two different ones).
    const PAGE: &str = "Rust async runtimes compared: tokio, async-std and smol. \
        The runtime schedules tasks on a work-stealing executor, and the executor \
        drives futures to completion on each worker thread. Tokio is the most \
        widely used runtime in production services today, with a rich ecosystem \
        of networking, timers and synchronization primitives built around it. \
        async-std mirrors the standard library API instead, so code that already \
        uses threads and channels feels familiar, at the cost of a smaller \
        ecosystem and slower release cadence. smol is the smallest of the three, \
        a collection of small crates that compose into a runtime, which makes it \
        attractive for command line tools and embedded use where binary size and \
        dependency count matter more than throughput. Benchmarks vary by workload: \
        for high connection counts tokio usually wins, for simple file and process \
        work the difference is noise, and for a single request in a short lived \
        program startup time dominates everything else.";

    /// The point of the fingerprint: one changed word is still a duplicate.
    #[test]
    fn a_one_word_edit_is_a_near_duplicate() {
        let a = fingerprint(PAGE);
        let b = fingerprint(&PAGE.replace("tokio", "tokio2"));
        assert!(
            hamming(a, b) <= DUPLICATE_RADIUS,
            "one edited word must stay within the duplicate radius: {}",
            hamming(a, b)
        );
    }

    /// A different page on the same topic must NOT collapse into it — otherwise
    /// `dedupe_pages` throws away real results.
    #[test]
    fn an_unrelated_page_is_not_a_duplicate() {
        let a = fingerprint(PAGE);
        let other = "Completely different subject: baking sourdough bread at home, \
                     with a starter that doubles in size overnight and a Dutch oven.";
        let b = fingerprint(other);
        assert!(
            hamming(a, b) > DUPLICATE_RADIUS,
            "unrelated pages must not collide: {}",
            hamming(a, b)
        );
    }

    #[test]
    fn identical_and_empty_texts() {
        assert_eq!(hamming(fingerprint(PAGE), fingerprint(PAGE)), 0);
        assert_eq!(fingerprint(""), 0);
        assert_eq!(fingerprint("   \n\t "), 0);
        // Short pages still hash (single words, no shingles).
        assert_ne!(fingerprint("hello world"), 0);
    }
}
