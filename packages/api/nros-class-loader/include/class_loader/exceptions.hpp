/*
 * Software License Agreement (BSD License)
 *
 * Copyright (c) 2012, Willow Garage, Inc.
 * All rights reserved.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the copyright holders nor the names of its
 *       contributors may be used to endorse or promote products derived from
 *       this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// nano-ros stand-in for class_loader 2.2.0's exceptions.hpp: the same
// five classes with the same bases, declared where the surface has
// std::runtime_error and std::string. Without them no call throws: a miss
// takes nros_plugin_fatal with the message the exception would carry.
#ifndef CLASS_LOADER__EXCEPTIONS_HPP_
#define CLASS_LOADER__EXCEPTIONS_HPP_

#include "class_loader/nros_plugin.hpp"

#if NROS_PLUGIN_HAS_STDEXCEPT && NROS_PLUGIN_HAS_STRING

namespace class_loader {

class ClassLoaderException : public std::runtime_error {
  public:
    explicit inline ClassLoaderException(const std::string& error_desc)
        : std::runtime_error(error_desc) {}
};

class LibraryLoadException : public ClassLoaderException {
  public:
    explicit inline LibraryLoadException(const std::string& error_desc)
        : ClassLoaderException(error_desc) {}
};

class LibraryUnloadException : public ClassLoaderException {
  public:
    explicit inline LibraryUnloadException(const std::string& error_desc)
        : ClassLoaderException(error_desc) {}
};

class CreateClassException : public ClassLoaderException {
  public:
    explicit inline CreateClassException(const std::string& error_desc)
        : ClassLoaderException(error_desc) {}
};

class NoClassLoaderExistsException : public ClassLoaderException {
  public:
    explicit inline NoClassLoaderExistsException(const std::string& error_desc)
        : ClassLoaderException(error_desc) {}
};

} // namespace class_loader

#endif

// Raise `Exception` (a class of this header or of pluginlib's) carrying
// `message`, or, where exceptions are off, take the fatal path with it.
// `what` names the call for the fatal path.
#if NROS_PLUGIN_THROWS
#define NROS_PLUGIN_RAISE(Exception, what, message)                                                 \
    throw((void)(what), Exception(std::string((message).c_str())))
#else
#define NROS_PLUGIN_RAISE(Exception, what, message) nros_plugin_fatal((what), (message).c_str())
#endif

#endif // CLASS_LOADER__EXCEPTIONS_HPP_
