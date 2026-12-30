//! The chapters of a file: which one a place is in, and where the next one starts.

/// A file with more keeps its first ones.
pub const MOST: usize = 1000;
/// Further into a chapter than this, previous goes to its start, as for files.
const AT_START: f64 = 3.0;
/// The clock can stand this little before a place that it was sent to.
const TOLERANCE: f64 = 0.05;
/// A jump stops this much before the end of the file.
const BEFORE_END: f64 = 0.1;

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub name: String,
}

/// The chapters that can be gone to, as they follow each other. They come from the file, and one
/// alone is only the file itself. Those without a name are numbered.
pub fn in_order(found: Vec<Chapter>, duration: Option<f64>) -> Vec<Chapter> {
    let end = duration.unwrap_or(f64::MAX);
    let mut chapters: Vec<Chapter> = found
        .into_iter()
        .filter(|chapter| chapter.start.is_finite() && chapter.start <= end - BEFORE_END)
        .map(|chapter| Chapter {
            start: chapter.start.max(0.0),
            ..chapter
        })
        .collect();
    chapters.sort_by(|one, other| one.start.total_cmp(&other.start));
    chapters.dedup_by(|later, first| later.start - first.start < TOLERANCE);

    if chapters.len() < 2 {
        chapters.clear();
    }

    for (index, chapter) in chapters.iter_mut().enumerate() {
        if chapter.name.is_empty() {
            chapter.name = format!("Chapter {}", index + 1);
        }
    }

    chapters
}

/// The chapter that `position` is in. None before the first one.
pub fn at(chapters: &[Chapter], position: f64) -> Option<usize> {
    chapters
        .partition_point(|chapter| chapter.start <= position + TOLERANCE)
        .checked_sub(1)
}

pub fn next(chapters: &[Chapter], position: f64) -> Option<usize> {
    let next = at(chapters, position).map_or(0, |now| now + 1);

    (next < chapters.len()).then_some(next)
}

/// The start of this chapter, or of the one before when it has only just begun.
pub fn previous(chapters: &[Chapter], position: f64) -> Option<usize> {
    let now = at(chapters, position)?;

    if position - chapters[now].start > AT_START {
        return Some(now);
    }

    Some(now.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters(starts: &[f64]) -> Vec<Chapter> {
        starts
            .iter()
            .map(|start| Chapter {
                start: *start,
                name: String::new(),
            })
            .collect()
    }

    #[test]
    fn chapters_that_cannot_be_gone_to_are_left_out() {
        let mut found = chapters(&[60.0, -0.02, f64::NAN, 30.0, 30.01, 500.0, 99.95]);
        found[3].name = "The bridge".into();
        let list = in_order(found, Some(100.0));

        let starts: Vec<f64> = list.iter().map(|chapter| chapter.start).collect();
        assert_eq!(starts, [0.0, 30.0, 60.0]);
        let names: Vec<&str> = list.iter().map(|chapter| chapter.name.as_str()).collect();
        assert_eq!(names, ["Chapter 1", "The bridge", "Chapter 3"]);
        assert_eq!(in_order(chapters(&[0.0]), Some(100.0)), []);
    }

    #[test]
    fn next_and_previous_go_from_one_start_to_another() {
        let list = chapters(&[10.0, 30.0, 60.0]);

        assert_eq!((next(&list, 5.0), previous(&list, 5.0)), (Some(0), None));
        // Just sent to its start, the second one goes on to the third and back to the first.
        assert_eq!(
            (next(&list, 29.99), previous(&list, 29.99)),
            (Some(2), Some(0))
        );
        assert_eq!(previous(&list, 40.0), Some(1));
        assert_eq!(next(&list, 70.0), None);
        assert_eq!(previous(&list, 11.0), Some(0));
    }
}
