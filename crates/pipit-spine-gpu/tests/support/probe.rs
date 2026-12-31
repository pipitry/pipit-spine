use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

struct Probe;

#[global_allocator]
static ALLOCATOR: Probe = Probe;

thread_local! {
    // 仅计量当前测试线程；常量初始化且无析构，分配路径不调用日志或容器。
    static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

// SAFETY: 原样委托给 System；默认的 alloc_zeroed/realloc 也经过 alloc。
unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get().map(|v| v + 1)));
        // SAFETY: 调用方满足 GlobalAlloc 的布局契约。
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: 此指针及其布局来自同一 System 分配器。
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub fn measured(f: impl FnOnce()) -> usize {
    ALLOCATIONS.set(Some(0));
    f();
    ALLOCATIONS.take().unwrap()
}
