#!/usr/bin/env python3
"""Runs a program and lists every DLL Windows loads into it, with its full path.

x2t.exe without arguments prints its version and ends at once, too soon to
ask it for its modules from outside. So it is started the way a debugger
starts a program: Windows then reports each DLL as it is loaded, with a
handle to the file it was read from, from the first one to the end of the
run. The DLLs of the import table come first; the ones the program asks for
later (LoadLibrary) follow.

Usage: loaded_modules.py OUT_FILE PROGRAM [ARGUMENT...]
Writes one full path per line to OUT_FILE, the program itself first. The
output of the program goes where the output of this script goes.
Exit code 1 when the program cannot be started or does not end in 5 minutes.
"""

import ctypes
import os
import subprocess
import sys
from ctypes import wintypes

DEBUG_ONLY_THIS_PROCESS = 0x00000002
EXCEPTION_DEBUG_EVENT = 1
CREATE_PROCESS_DEBUG_EVENT = 3
EXIT_PROCESS_DEBUG_EVENT = 5
LOAD_DLL_DEBUG_EVENT = 6
EXCEPTION_BREAKPOINT = 0x80000003
DBG_CONTINUE = 0x00010002
DBG_EXCEPTION_NOT_HANDLED = 0x80010001
TIMEOUT_MS = 300000
PATH_LENGTH = 2048


class StartupInfo(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("lpReserved", wintypes.LPWSTR), ("lpDesktop", wintypes.LPWSTR),
                ("lpTitle", wintypes.LPWSTR), ("dwX", wintypes.DWORD), ("dwY", wintypes.DWORD),
                ("dwXSize", wintypes.DWORD), ("dwYSize", wintypes.DWORD), ("dwXCountChars", wintypes.DWORD),
                ("dwYCountChars", wintypes.DWORD), ("dwFillAttribute", wintypes.DWORD), ("dwFlags", wintypes.DWORD),
                ("wShowWindow", wintypes.WORD), ("cbReserved2", wintypes.WORD), ("lpReserved2", ctypes.c_void_p),
                ("hStdInput", wintypes.HANDLE), ("hStdOutput", wintypes.HANDLE), ("hStdError", wintypes.HANDLE)]


class ProcessInformation(ctypes.Structure):
    _fields_ = [("hProcess", wintypes.HANDLE), ("hThread", wintypes.HANDLE),
                ("dwProcessId", wintypes.DWORD), ("dwThreadId", wintypes.DWORD)]


class CreateProcessInfo(ctypes.Structure):
    _fields_ = [("hFile", wintypes.HANDLE), ("hProcess", wintypes.HANDLE), ("hThread", wintypes.HANDLE)]


class LoadDllInfo(ctypes.Structure):
    _fields_ = [("hFile", wintypes.HANDLE), ("lpBaseOfDll", ctypes.c_void_p)]


class EventData(ctypes.Union):
    # The largest member of the union Windows fills is 160 bytes on x64.
    _fields_ = [("code", wintypes.DWORD), ("process", CreateProcessInfo), ("dll", LoadDllInfo),
                ("raw", ctypes.c_byte * 160)]


class DebugEvent(ctypes.Structure):
    _fields_ = [("dwDebugEventCode", wintypes.DWORD), ("dwProcessId", wintypes.DWORD),
                ("dwThreadId", wintypes.DWORD), ("u", EventData)]


def windows_api():
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateProcessW.argtypes = [wintypes.LPCWSTR, wintypes.LPWSTR, ctypes.c_void_p, ctypes.c_void_p,
                                        wintypes.BOOL, wintypes.DWORD, ctypes.c_void_p, wintypes.LPCWSTR,
                                        ctypes.POINTER(StartupInfo), ctypes.POINTER(ProcessInformation)]
    kernel32.WaitForDebugEvent.argtypes = [ctypes.POINTER(DebugEvent), wintypes.DWORD]
    kernel32.ContinueDebugEvent.argtypes = [wintypes.DWORD, wintypes.DWORD, wintypes.DWORD]
    kernel32.GetFinalPathNameByHandleW.argtypes = [wintypes.HANDLE, wintypes.LPWSTR, wintypes.DWORD, wintypes.DWORD]
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
    return kernel32


def path_of(kernel32, file_handle):
    """The path of an open file, without the \\\\?\\ Windows puts in front of it."""
    if not file_handle:
        return "?"
    name = ctypes.create_unicode_buffer(PATH_LENGTH)
    if not kernel32.GetFinalPathNameByHandleW(file_handle, name, PATH_LENGTH, 0):
        return "?"
    kernel32.CloseHandle(file_handle)
    return name.value[4:] if name.value.startswith("\\\\?\\") else name.value


def start(kernel32, command):
    """Starts the program as its debugger and returns its process information."""
    startup = StartupInfo()
    startup.cb = ctypes.sizeof(startup)
    process = ProcessInformation()
    line = ctypes.create_unicode_buffer(subprocess.list2cmdline(command))
    folder = os.path.dirname(os.path.abspath(command[0]))
    if not kernel32.CreateProcessW(None, line, None, None, True, DEBUG_ONLY_THIS_PROCESS, None, folder,
                                   ctypes.byref(startup), ctypes.byref(process)):
        raise ctypes.WinError(ctypes.get_last_error())
    return process


def follow(kernel32, process):
    """Lets the program run to its end. Returns the paths it loaded and its exit code."""
    paths = []
    event = DebugEvent()
    while True:
        if not kernel32.WaitForDebugEvent(ctypes.byref(event), TIMEOUT_MS):
            kernel32.TerminateProcess(process.hProcess, 1)
            sys.exit("ERROR: the program did not end in %d s" % (TIMEOUT_MS // 1000))
        status = DBG_CONTINUE
        kind = event.dwDebugEventCode
        if kind == CREATE_PROCESS_DEBUG_EVENT:
            paths.append(path_of(kernel32, event.u.process.hFile))
        elif kind == LOAD_DLL_DEBUG_EVENT:
            paths.append(path_of(kernel32, event.u.dll.hFile))
        elif kind == EXCEPTION_DEBUG_EVENT and event.u.code != EXCEPTION_BREAKPOINT:
            # Not ours to handle: the program sees it as it would without us.
            status = DBG_EXCEPTION_NOT_HANDLED
        elif kind == EXIT_PROCESS_DEBUG_EVENT:
            kernel32.ContinueDebugEvent(event.dwProcessId, event.dwThreadId, status)
            return paths, event.u.code
        kernel32.ContinueDebugEvent(event.dwProcessId, event.dwThreadId, status)


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    if os.name != "nt":
        sys.exit("ERROR: loaded_modules.py needs Windows")
    # A program that is being debugged gets a slower heap unless told otherwise.
    os.environ["_NO_DEBUG_HEAP"] = "1"
    sys.stdout.flush()
    kernel32 = windows_api()
    paths, exit_code = follow(kernel32, start(kernel32, sys.argv[2:]))
    with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(paths) + "\n")
    print("exit code %d, %d modules" % (exit_code, len(paths)))


if __name__ == "__main__":
    main()
