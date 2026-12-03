# CMake, Ninja, Clang and the usual debugging tools, on top of build-essential.
DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=300 install -y -qq cmake ninja-build clang gdb valgrind pkg-config >/dev/null
