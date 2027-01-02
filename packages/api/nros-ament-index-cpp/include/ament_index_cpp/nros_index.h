/*
 * ament_index_cpp/nros_index.h -- the C ABI behind nano-ros's ament_index_cpp.
 *
 * Not an upstream header. nano-ros's ament_index_cpp answers every lookup
 * from one image-wide index and one install prefix decided at run time.
 * This header is the contract between the header-only API and the three
 * things that supply those answers:
 *
 *   nros_ament_index()        the index: every package of the image's
 *                             package.xml closure, and the resource markers
 *                             its packages install. Generated into the entry
 *                             translation unit.
 *   nros_ament_index_prefix() the install prefix, decided at run time per
 *                             platform. It never returns NULL: a platform
 *                             that cannot provide one takes the fatal path
 *                             itself, naming why.
 *   nros_ament_index_fatal()  the loud failure for a miss no caller can
 *                             handle: an nros_log error naming the subject,
 *                             then the image's halt. Never returns.
 *
 * An image that includes these headers and calls them without the generated
 * index fails to link on nros_ament_index, which is the intended failure: no
 * lookup ever answers from an empty table.
 *
 * Every pointer is to read-only data that lives as long as the image, so a
 * lookup never allocates and is safe to call at any time.
 */
#ifndef AMENT_INDEX_CPP__NROS_INDEX_H_
#define AMENT_INDEX_CPP__NROS_INDEX_H_

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* One resource marker: share/ament_index/resource_index/<type>/<name>, and the
 * marker file's content. The `packages` type is never listed here; it is
 * answered from `packages`. */
typedef struct nros_ament_index_resource_t {
    const char* type;
    const char* name;
    const char* content;
    size_t content_len;
} nros_ament_index_resource_t;

typedef struct nros_ament_index_t {
    /* Every package name of the image's closure, each once. */
    const char* const* packages;
    size_t package_count;
    /* Every resource marker the closure's packages install, each (type, name)
     * once. */
    const nros_ament_index_resource_t* resources;
    size_t resource_count;
} nros_ament_index_t;

const nros_ament_index_t* nros_ament_index(void);

const char* nros_ament_index_prefix(void);

#if defined(__cplusplus)
[[noreturn]]
#elif defined(__GNUC__)
__attribute__((noreturn))
#endif
void nros_ament_index_fatal(const char *what, const char *subject);

#ifdef __cplusplus
}
#endif

#endif /* AMENT_INDEX_CPP__NROS_INDEX_H_ */
