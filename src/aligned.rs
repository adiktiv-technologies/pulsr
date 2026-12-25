use crate::{buffer::column, AllocError};
use alloc::alloc::{alloc, dealloc, Layout};
use core::{ptr::NonNull, slice};

/// Fixed storage, either completely initialized or empty.
pub(crate) struct Aligned<T: Copy> {
    ptr: NonNull<T>,
    layout: Layout,
    len: usize,
    ready: bool,
}
impl<T: Copy> Aligned<T> {
    pub fn new(len: usize) -> Result<Self, AllocError> {
        let invalid = AllocError::InvalidCapacity {
            requested: len,
            min_required: 1,
        };
        let layout = column::<T>(len).map_err(|_| invalid)?;
        if layout.size() == 0 {
            return Err(invalid);
        }
        // SAFETY: checked nonzero layout, aligned for T, owned until Drop.
        let ptr = NonNull::new(unsafe { alloc(layout) })
            .ok_or(AllocError::VmMappingFailed)?
            .cast();
        Ok(Self {
            ptr,
            layout,
            len,
            ready: false,
        })
    }
    pub const fn len(&self) -> usize {
        self.len
    }
    pub fn as_ptr(&self) -> *const T {
        self.ptr.as_ptr()
    }
    pub fn write(&mut self, values: &[T]) {
        assert_eq!(values.len(), self.len);
        // SAFETY: exclusive storage, disjoint input with exactly len Copy values.
        unsafe {
            self.ptr
                .as_ptr()
                .copy_from_nonoverlapping(values.as_ptr(), self.len)
        }
        self.ready = true;
    }
    pub fn values(&self) -> &[T] {
        assert!(self.ready);
        // SAFETY: ready is set only after the entire allocation has been written.
        unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
    #[cfg(feature = "fft")]
    pub fn from_fn(len: usize, mut f: impl FnMut(usize) -> T) -> Result<Self, AllocError> {
        let mut data = Self::new(len)?;
        for i in 0..len {
            // SAFETY: fresh allocation, i < len. T needs no drop on partial initialization.
            unsafe { data.ptr.as_ptr().add(i).write(f(i)) }
        }
        data.ready = true;
        Ok(data)
    }
    #[cfg(feature = "fft")]
    pub fn values_mut(&mut self) -> &mut [T] {
        assert!(self.ready);
        // SAFETY: exclusively borrowed, aligned and fully initialized.
        unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}
impl<T: Copy> Drop for Aligned<T> {
    fn drop(&mut self) {
        // SAFETY: unique owner, original layout and pointer. Copy types need no drop.
        unsafe { dealloc(self.ptr.as_ptr().cast(), self.layout) }
    }
}
