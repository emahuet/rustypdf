/* For the tests under Wine in the CI only, never shipped. Rust's standard library asks
 * bcryptprimitives.dll for random numbers, and Wine 8 (Debian 12) does not have it yet.
 * To be dropped once the runners' Wine does. */
#include <windows.h>

BOOLEAN WINAPI SystemFunction036(PVOID buffer, ULONG length);

__declspec(dllexport) BOOL WINAPI ProcessPrng(PBYTE buffer, SIZE_T length) {
    return SystemFunction036(buffer, (ULONG)length);
}
