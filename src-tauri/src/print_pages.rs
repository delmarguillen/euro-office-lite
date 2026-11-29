// The pages picked in a print dialog, and the change stream that makes x2t
// drop the others from the PDF.

// The pages of ranges like "0-2,4,9-11", as the print portal writes them:
// counted from 0, both ends included. Each page comes once and in document
// order, whatever the order of the ranges; pages past the document are left
// out, and so is a piece that is not a range.
pub fn pages_in_ranges(ranges: &str, page_count: usize) -> Vec<usize> {
    let mut picked = vec![false; page_count];
    for piece in ranges.split(',') {
        let Some((first, last)) = range_ends(piece) else {
            continue;
        };
        for slot in picked.iter_mut().take(last.saturating_add(1)).skip(first) {
            *slot = true;
        }
    }
    (0..page_count).filter(|&page| picked[page]).collect()
}

// "4" is the page 4 alone; "0-2" runs from 0 to 2.
fn range_ends(piece: &str) -> Option<(usize, usize)> {
    let (first, last) = piece.split_once('-').unwrap_or((piece, piece));
    let first = first.trim().parse().ok()?;
    let last = last.trim().parse().ok()?;
    (first <= last).then_some((first, last))
}

// The command of the PDF editor's change stream that removes a page: its
// length, the command and the index of the page, in little-endian.
const REMOVE_PAGE: u8 = 2;
const REMOVE_PAGE_LENGTH: u32 = 9;

// The changes that leave only `kept` in a PDF of `page_count` pages, as the
// PDF editor writes them when pages are deleted. A removal names the page by
// its index at that moment: each one shifts the pages after it. `kept` is in
// document order, as pages_in_ranges gives it, and is walked once.
pub fn changes_keeping(kept: &[usize], page_count: usize) -> Vec<u8> {
    let mut changes = b"%PDF".to_vec();
    let mut removed = 0;
    let mut kept = kept.iter().peekable();
    for page in 0..page_count {
        if kept.next_if_eq(&&page).is_some() {
            continue;
        }
        changes.extend_from_slice(&REMOVE_PAGE_LENGTH.to_le_bytes());
        changes.push(REMOVE_PAGE);
        changes.extend_from_slice(&((page - removed) as u32).to_le_bytes());
        removed += 1;
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_counts_from_zero_and_includes_both_ends() {
        assert_eq!(pages_in_ranges("1-2", 5), vec![1, 2]);
        assert_eq!(pages_in_ranges("0-2,4", 5), vec![0, 1, 2, 4]);
        assert_eq!(pages_in_ranges("3", 5), vec![3]);
    }

    #[test]
    fn pages_come_once_and_in_document_order() {
        assert_eq!(pages_in_ranges("4,0-1,1-2", 5), vec![0, 1, 2, 4]);
    }

    #[test]
    fn pages_past_the_document_are_left_out() {
        assert_eq!(pages_in_ranges("3-9", 5), vec![3, 4]);
        assert_eq!(pages_in_ranges("7-9", 5), Vec::<usize>::new());
        assert_eq!(pages_in_ranges("0-2", 0), Vec::<usize>::new());
    }

    #[test]
    fn a_piece_that_is_not_a_range_is_left_out() {
        assert_eq!(pages_in_ranges(" 1 - 2 ,x,,3-1,-4,2-", 5), vec![1, 2]);
        assert_eq!(pages_in_ranges("", 5), Vec::<usize>::new());
    }

    #[test]
    fn a_range_as_wide_as_a_number_can_be_does_not_overflow() {
        let widest = format!("0-{}", usize::MAX);
        assert_eq!(pages_in_ranges(&widest, 3), vec![0, 1, 2]);
    }

    #[test]
    fn keeping_every_page_removes_none() {
        assert_eq!(changes_keeping(&[0, 1, 2], 3), b"%PDF");
    }

    // Looking each page up in `kept` took a time that grew with the square of
    // the pages: hours for a document this long.
    #[test]
    fn a_long_document_is_cut_in_one_pass() {
        let page_count = 2_000_000;
        let kept: Vec<usize> = (1..page_count).collect();
        let changes = changes_keeping(&kept, page_count);
        assert_eq!(changes.len(), b"%PDF".len() + REMOVE_PAGE_LENGTH as usize);
    }

    #[test]
    fn each_removal_counts_the_pages_already_gone() {
        // Pages 2 and 3 of 5: page 0 goes first; pages 3 and 4 are then at 2.
        let mut expected = b"%PDF".to_vec();
        for index in [0u32, 2, 2] {
            expected.extend_from_slice(&[9, 0, 0, 0, 2]);
            expected.extend_from_slice(&index.to_le_bytes());
        }
        assert_eq!(changes_keeping(&[1, 2], 5), expected);
    }
}
