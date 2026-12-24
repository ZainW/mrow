//! A made-up ledger: every shape of function and call the analysis looks for in Rust.
use std::collections::HashMap;

pub struct Ledger<T> {
    rows: HashMap<String, T>,
}

impl<T: Clone + Default> Ledger<T> {
    pub const fn new() -> Self
    where
        T: Copy,
    {
        todo!()
    }

    pub async unsafe fn read<'a>(&'a self, key: &str) -> Option<&'a T> {
        self.rows.get(key).map(|row| audit(row))
    }

    fn empty(&self) {}
}

trait Audit {
    fn declared(&self);
    fn provided(&self) -> usize {
        Self::count(self) + <Self as Audit>::count(self)
    }
    fn count(&self) -> usize;
}

extern "C" {
    fn native(x: i32) -> i32;
}

fn audit<T>(row: &T) -> &T {
    fn nested() -> r#type {
        inner::<u8>();
        Vec::<u8>::with_capacity(3)
    }
    nested();
    (|| 1)();
    handlers[0](row);
    self::path::call(row);
    make()(row);
    matches!(call_in_macro(), Some(_));
    unsafe { native(1) };
    row
}

macro_rules! define {
    ($name:ident) => {
        fn $name() {}
    };
}

fn été() -> &'static str {
    r#"fn not_one() { call(); }"#; // fn nor_this() {}
    "😀".len().max(ünï(2)).to_string().leak()
}
