// GitHub #8284 (RFC-0163 D1) -- ament_index_cpp call sites, spelled as
// upstream code spells them: std::string, std::map and std::list on the
// caller's side, a string literal or a std::string for the package name, a
// relative path concatenated onto the result, and a catch of
// PackageNotFoundError.
//
// The same file compiles unchanged against ROS Humble's own
// ament_index_cpp 1.4.1 headers (parity, measured), and against nano-ros's in
// `just check cpp-runtime`, where ament_index_cpp_port_runtime.cpp calls each
// function and checks what it returns.
#ifndef NROS_TESTS_AMENT_INDEX_CPP_UPSTREAM_CALL_SITES_HPP
#define NROS_TESTS_AMENT_INDEX_CPP_UPSTREAM_CALL_SITES_HPP

#include <fstream>
#include <list>
#include <map>
#include <stdexcept>
#include <string>

#include "ament_index_cpp/get_package_prefix.hpp"
#include "ament_index_cpp/get_package_share_directory.hpp"
#include "ament_index_cpp/get_packages_with_prefixes.hpp"
#include "ament_index_cpp/get_resource.hpp"
#include "ament_index_cpp/get_resources.hpp"
#include "ament_index_cpp/get_search_paths.hpp"
#include "ament_index_cpp/has_resource.hpp"

namespace call_sites {

// A loader taking `const std::string&`, as YAML::LoadFile does.
inline std::string load_file(const std::string& path) {
    return path;
}

// autoware_utils_system-style: the share directory as a std::string, then a
// file under it.
inline std::string config_path(const std::string& package) {
    const std::string dir = ament_index_cpp::get_package_share_directory(package);
    return dir + "/config/params.yaml";
}

// One expression, literal package, passed straight to a std::string loader.
inline std::string inline_config_path() {
    return load_file(ament_index_cpp::get_package_share_directory("pkg_a") + "/config/x.yaml");
}

// A relative path held in a std::string, appended to the result.
inline std::string joined_path(const std::string& rel) {
    return ament_index_cpp::get_package_share_directory("pkg_a") + rel;
}

// std::ifstream opened on the share path: compiles (the file is never there).
inline bool open_in_share() {
    std::ifstream in(ament_index_cpp::get_package_share_directory("pkg_a") + "/none.yaml");
    return in.is_open();
}

inline std::string prefix_of(const char* package) {
    std::string prefix = ament_index_cpp::get_package_prefix(package);
    return prefix;
}

// The upstream miss: a catch by PackageNotFoundError, then by its base.
inline std::string share_or_message(const std::string& package) {
    try {
        return ament_index_cpp::get_package_share_directory(package);
    } catch (const ament_index_cpp::PackageNotFoundError& e) {
        return std::string("not found: ") + e.what();
    }
}

inline bool missing_is_out_of_range(const std::string& package) {
    try {
        (void)ament_index_cpp::get_package_prefix(package);
    } catch (const std::out_of_range&) {
        return true;
    }
    return false;
}

inline std::map<std::string, std::string> packages() {
    return ament_index_cpp::get_packages_with_prefixes();
}

inline std::map<std::string, std::string> resources(const std::string& type) {
    std::map<std::string, std::string> found = ament_index_cpp::get_resources(type);
    return found;
}

inline std::list<std::string> search_paths() {
    return ament_index_cpp::get_search_paths();
}

inline bool resource(const std::string& type, const std::string& name, std::string& content,
                     std::string* prefix) {
    return ament_index_cpp::get_resource(type, name, content, prefix);
}

inline bool resource_no_prefix(const char* type, const std::string& name, std::string& content) {
    return ament_index_cpp::get_resource(type, name, content);
}

inline bool has(const std::string& type, const std::string& name) {
    return ament_index_cpp::has_resource(type, name);
}

inline bool has_with_prefix(const std::string& type, const std::string& name, std::string& prefix) {
    return ament_index_cpp::has_resource(type, name, &prefix);
}

} // namespace call_sites

#endif // NROS_TESTS_AMENT_INDEX_CPP_UPSTREAM_CALL_SITES_HPP
