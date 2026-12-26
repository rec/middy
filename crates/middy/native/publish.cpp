// Publish a finished file in the same directory without replacing a competing
// writer's destination. Return the native error code for Rust's io::Error.
#if defined(_WIN32)
#include <windows.h>
extern "C" int md_publish_new(const wchar_t *source, const wchar_t *target) {
  return MoveFileExW(source, target, 0) ? 0 : static_cast<int>(GetLastError());
}
#else
#include <cerrno>
#include <cstdio>
#if defined(__linux__)
#include <fcntl.h>
#include <linux/fs.h>
#include <sys/syscall.h>
#include <unistd.h>
#endif

extern "C" int md_publish_new(const char *source, const char *target) {
#if defined(__APPLE__)
  return renamex_np(source, target, RENAME_EXCL) == 0 ? 0 : errno;
#elif defined(__linux__) && defined(SYS_renameat2)
  // The kernel supports this operation on systems predating glibc's wrapper.
  return syscall(SYS_renameat2, AT_FDCWD, source, AT_FDCWD, target,
                 RENAME_NOREPLACE) == 0 ? 0 : errno;
#else
  return ENOTSUP;
#endif
}
#endif
