/*
 * The image's bundled asset store: the files its packages
 * install to share/, linked into read-only data, and the reader over them.
 *
 * The build generates the store (one translation unit per image) and
 * defines `nros_asset_store`; the platform's file layer calls the reader
 * to answer opens under the image's install prefix. Neither is part of
 * the ROS user API: a package reads its files through ament_index_cpp and
 * the ordinary libc or C++ file calls.
 *
 * Paths are relative to the prefix, with no leading '/':
 * "share/<pkg>/config/x.yaml". Errors are negative errno values
 * (-ENOENT, -EISDIR, -EMFILE, -EBADF, -EINVAL). A file the store does not
 * hold is -ENOENT, never an empty file, and the first miss for a path logs
 * one error naming it.
 */
#ifndef NROS_ASSETS_H
#define NROS_ASSETS_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/** One bundled file: its path, and where its bytes lie in the blob. */
typedef struct nros_asset_entry_t {
    const char* path;
    uint32_t path_len;
    uint32_t offset;
    uint32_t len;
} nros_asset_entry_t;

/** One open-file slot. Zero-initialised is free; never touch the fields. */
typedef struct nros_asset_slot_t {
    uint32_t _entry;
    uint32_t _pos;
} nros_asset_slot_t;

/**
 * The store. `struct_size` is `sizeof(nros_asset_store_t)`; the reader
 * checks it on every call and refuses a store laid out differently
 * (-EINVAL). `entries` are sorted by path, bytewise, with no duplicates.
 */
typedef struct nros_asset_store_t {
    uint32_t struct_size;
    uint32_t entry_count;
    const nros_asset_entry_t* entries;
    const uint8_t* blob;
    uint32_t blob_len;
    uint32_t slot_count;
    nros_asset_slot_t* slots;
} nros_asset_store_t;

/** The image's store, defined by the generated store translation unit. */
extern const nros_asset_store_t nros_asset_store;

/** Open the bundled file at `path`: a descriptor >= 0, or -errno. */
int nros_assets_open(const nros_asset_store_t* store, const char* path);
/** Read up to `n` bytes: the count (0 at the end), or -errno. */
ptrdiff_t nros_assets_read(const nros_asset_store_t* store, int fd, void* buf, size_t n);
/** Move the position as lseek does (whence 0, 1, 2): the new position, or -errno. */
int64_t nros_assets_lseek(const nros_asset_store_t* store, int fd, int64_t offset, int whence);
/** The open file's size in bytes, or -errno. */
int64_t nros_assets_size(const nros_asset_store_t* store, int fd);
/** Close the file: 0, or -errno. */
int nros_assets_close(const nros_asset_store_t* store, int fd);
/** 1 if `path` is a directory of the store, 0 if not, or -errno. */
int nros_assets_is_dir(const nros_asset_store_t* store, const char* path);
/**
 * The next child of directory `dir` after `*cursor` (start at 0): writes its
 * name, not NUL-terminated, to `*name` and `*name_len` and returns 1; returns
 * 0 at the end, or -errno.
 */
int nros_assets_dir_next(const nros_asset_store_t* store, const char* dir, size_t* cursor,
                         const char** name, size_t* name_len);

#ifdef __cplusplus
}
#endif

#endif /* NROS_ASSETS_H */
