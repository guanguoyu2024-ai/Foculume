// zed-async-tar 只用 set，旧版 xattr 仍引用 Linux libc 已移除的 ENOATTR。
pub use xattr_current::set;
