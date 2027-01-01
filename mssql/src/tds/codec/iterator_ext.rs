use std::fmt::{Display, Write};

pub(crate) trait IteratorJoin {
    fn join(self, sep: &str) -> String;
}

impl<T, I> IteratorJoin for T
where
    T: Iterator<Item = I>,
    I: Display,
{
    #[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
    fn join(mut self, sep: &str) -> String {
        let (lower_bound, _) = self.size_hint();
        let mut out = String::with_capacity(sep.len() * lower_bound);

        if let Some(first_item) = self.next() {
            write!(out, "{}", first_item).unwrap();
        }

        for item in self {
            out.push_str(sep);
            write!(out, "{}", item).unwrap();
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::IteratorJoin;

    #[test]
    fn joins_empty_single_and_multiple_iterators() {
        assert_eq!("", std::iter::empty::<u8>().join(","));
        assert_eq!("1", [1].into_iter().join(","));
        assert_eq!("1,2,3", [1, 2, 3].into_iter().join(","));
    }
}
