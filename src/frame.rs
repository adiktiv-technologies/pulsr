use core::marker::PhantomData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchMeta {
    pub id_start: u64,
    pub id_end: u64,
    pub t_start: u64,
    pub t_end: u64,
}
impl BatchMeta {
    #[inline(always)]
    pub const fn single(batch_id: u64, t_start: u64, t_end: u64) -> Self {
        Self {
            id_start: batch_id,
            id_end: batch_id,
            t_start,
            t_end,
        }
    }
    /// Keeps the outer endpoints in stream order, without checking adjacency.
    #[inline(always)]
    pub const fn merge(self, last: Self) -> Self {
        Self {
            id_end: last.id_end,
            t_end: last.t_end,
            ..self
        }
    }
}

pub trait FrameFamily {
    type Frame<'a>;
}
pub struct SliceFamily<T>(PhantomData<T>);
impl<T: 'static> FrameFamily for SliceFamily<T> {
    type Frame<'a> = &'a [T];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackedSlice<'a, T> {
    pub meta: BatchMeta,
    pub values: &'a [T],
}
pub struct TrackedSliceFamily<T>(PhantomData<T>);
impl<T: 'static> FrameFamily for TrackedSliceFamily<T> {
    type Frame<'a> = TrackedSlice<'a, T>;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints() {
        let first = BatchMeta::single(0, 3, 5);
        let last = BatchMeta::single(1, 4, 8);
        assert_eq!(
            first.merge(first).merge(last),
            BatchMeta {
                id_start: 0,
                id_end: 1,
                t_start: 3,
                t_end: 8
            }
        );
    }
}
