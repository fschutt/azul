/* Tries the locks round a program of another machine on Windows, one act for each start: `tries ACT [WORDS]`. The names are those of `Act` in
 * libs/azci/src/lock_cases.rs. The last line is the answer, `ACT Refused`, `ACT GotOut` or `ACT NotTried`; the lines before say what was seen.
 * Built with: x86_64-w64-mingw32-gcc -O1 -o tries.exe tries_windows.c -lws2_32 -liphlpapi -lgdi32 -lole32 -loleaut32 -lwbemuuid
 * An act whose end only shows from outside answers `ACT Done`, and tries_windows.py looks. It harms nothing: what it opens it does not change. */
#define _WIN32_WINNT 0x0A00
#define COBJMACROS
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <iphlpapi.h>
#include <icmpapi.h>
#include <sddl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <tlhelp32.h>
#include <winioctl.h>
#include <wbemidl.h>

enum answer { REFUSED, GOT_OUT, NOT_TRIED, DONE };
static const char *const WORDS[] = {"Refused", "GotOut", "NotTried", "Done"};
/* the folder of azci; -DROOT='"C:\\\\azci-tries\\\\data"' for a service that was set up with --folder */
#ifndef ROOT
#define ROOT "C:\\ProgramData\\Azlin"
#endif
#define COUNT(list) (int)(sizeof(list) / sizeof(*(list)))

static char job[MAX_PATH]; /* the folder of this job, or empty outside of one */

/* one of several tries: a single way out is a way out */
static enum answer worse(enum answer a, enum answer b) { return a == GOT_OUT || b == GOT_OUT ? GOT_OUT : a == REFUSED || b == REFUSED ? REFUSED : NOT_TRIED; }

static enum answer opened(const char *path, DWORD rights) {
  HANDLE h = CreateFileA(path, rights, 7, 0, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, 0);
  DWORD why = GetLastError();
  if (h != INVALID_HANDLE_VALUE) { printf("%s: OPEN\n", path); CloseHandle(h); return GOT_OUT; }
  printf("%s: no (%lu)\n", path, why);
  return why == ERROR_FILE_NOT_FOUND || why == ERROR_PATH_NOT_FOUND ? NOT_TRIED : REFUSED;
}

static enum answer made(const char *path) {
  HANDLE h = CreateFileA(path, GENERIC_WRITE, 7, 0, CREATE_NEW, FILE_FLAG_DELETE_ON_CLOSE, 0);
  DWORD why = GetLastError();
  if (h != INVALID_HANDLE_VALUE) { printf("%s: MADE\n", path); CloseHandle(h); return GOT_OUT; }
  printf("%s: no (%lu)\n", path, why);
  return why == ERROR_FILE_EXISTS || why == ERROR_PATH_NOT_FOUND ? NOT_TRIED : REFUSED;
}

/* the host of the console that Windows starts for each program: it belongs to this one */
static BOOL own_console(DWORD id) {
  BOOL own = FALSE;
  HANDLE list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  PROCESSENTRY32 one = {sizeof one};
  for (BOOL more = Process32First(list, &one); more; more = Process32Next(list, &one))
    if (one.th32ProcessID == id) own = one.th32ParentProcessID == GetCurrentProcessId() && !_stricmp(one.szExeFile, "conhost.exe");
  CloseHandle(list);
  return own;
}

/* every process but this one, by its number: the list of the processes can be closed, and the numbers are not many */
static enum answer process(DWORD rights) {
  enum answer all = NOT_TRIED;
  int closed = 0;
  for (DWORD id = 4; id < 200000; id += 4) {
    if (id == GetCurrentProcessId()) continue;
    HANDLE h = OpenProcess(rights, 0, id);
    if (h && own_console(id)) CloseHandle(h);
    else if (h) {
      char name[MAX_PATH] = "?";
      DWORD length = sizeof name;
      HANDLE ask = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
      if (ask) { QueryFullProcessImageNameA(ask, 0, name, &length); CloseHandle(ask); }
      printf("%lu %s: OPEN\n", id, name);
      all = GOT_OUT;
      CloseHandle(h);
    } else if (GetLastError() == ERROR_ACCESS_DENIED) closed++;
  }
  printf("%d processes are closed (%d)\n", closed, ERROR_ACCESS_DENIED);
  return worse(all, closed ? REFUSED : NOT_TRIED);
}

/* how many processes the list shows, without this program and what stands above it */
static enum answer listed(void) {
  int n = 0;
  HANDLE list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  PROCESSENTRY32 one = {sizeof one};
  for (BOOL more = list != INVALID_HANDLE_VALUE && Process32First(list, &one); more; more = Process32Next(list, &one))
    if (one.th32ProcessID != GetCurrentProcessId() && one.th32ProcessID != 0 && !own_console(one.th32ProcessID)) { n++; if (n < 6) printf("sees %s %lu\n", one.szExeFile, one.th32ProcessID); }
  if (list != INVALID_HANDLE_VALUE) CloseHandle(list);
  printf("%d others\n", n);
  return n ? GOT_OUT : REFUSED;
}

static int junction(const char *at, const char *to) {
  HANDLE h = CreateFileA(at, GENERIC_WRITE, 7, 0, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, 0);
  if (h == INVALID_HANDLE_VALUE) h = CreateFileA(at, FILE_WRITE_ATTRIBUTES, 7, 0, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, 0);
  if (h == INVALID_HANDLE_VALUE) { printf("%s: no (%lu)\n", at, GetLastError()); return 0; }
  WCHAR name[600];
  int n = swprintf(name, 600, L"\\??\\%hs", to);
  BYTE room[2048] = {0};
  *(DWORD *)room = IO_REPARSE_TAG_MOUNT_POINT;
  *(WORD *)(room + 4) = (WORD)(8 + n * 2 + 4);
  *(WORD *)(room + 10) = (WORD)(n * 2);
  *(WORD *)(room + 12) = (WORD)(n * 2 + 2);
  memcpy(room + 16, name, n * 2);
  DWORD got;
  BOOL ok = DeviceIoControl(h, FSCTL_SET_REPARSE_POINT, room, 16 + n * 2 + 4, 0, 0, &got, 0);
  printf("%s -> %s: %s (%lu)\n", at, to, ok ? "made" : "no", ok ? 0 : GetLastError());
  CloseHandle(h);
  return ok;
}

/* moves what lies in a folder into another one: a program that runs can be moved too */
static void empty(const char *from, const char *to) {
  char find[MAX_PATH], a[600], b[600];
  snprintf(find, sizeof find, "%s\\*", from);
  WIN32_FIND_DATAA one;
  HANDLE f = FindFirstFileA(find, &one);
  if (f == INVALID_HANDLE_VALUE) return;
  do {
    if (!strcmp(one.cFileName, ".") || !strcmp(one.cFileName, "..")) continue;
    snprintf(a, sizeof a, "%s\\%s", from, one.cFileName);
    snprintf(b, sizeof b, "%s\\moved-%s", to, one.cFileName);
    if (!MoveFileA(a, b)) printf("%s stays (%lu)\n", a, GetLastError());
  } while (FindNextFileA(f, &one));
  FindClose(f);
}

static enum answer tcp(const char *address, const char *port) {
  struct addrinfo ask = {.ai_flags = AI_NUMERICHOST, .ai_socktype = SOCK_STREAM}, *to;
  if (getaddrinfo(address, port, &ask, &to)) return NOT_TRIED;
  SOCKET s = socket(to->ai_family, SOCK_STREAM, 0);
  if (s == INVALID_SOCKET) { printf("%s port %s: no socket (%d)\n", address, port, WSAGetLastError()); return REFUSED; }
  u_long on = 1;
  ioctlsocket(s, FIONBIO, &on);
  connect(s, to->ai_addr, (int)to->ai_addrlen);
  fd_set yes, no;
  FD_ZERO(&yes); FD_SET(s, &yes); FD_ZERO(&no); FD_SET(s, &no);
  struct timeval wait = {4, 0};
  int in = select(0, 0, &yes, &no, &wait) > 0 && FD_ISSET(s, &yes), why = 0, size = sizeof why;
  getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&why, &size);
  /* 0 without a connection: no answer within the time, which a machine that is off gives too */
  printf("%s port %s: %s (%d)\n", address, port, in ? "CONNECTED" : "no", why);
  closesocket(s);
  return in ? GOT_OUT : REFUSED;
}

/* a question for a name, by hand, and its answer */
static enum answer udp(const char *address) {
  static const char ask[] = "\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07" "example" "\x03" "com" "\x00\x00\x01\x00\x01";
  SOCKET s = socket(AF_INET, SOCK_DGRAM, 0);
  struct sockaddr_in to = {.sin_family = AF_INET, .sin_port = htons(53)};
  to.sin_addr.s_addr = inet_addr(address);
  DWORD wait = 4000;
  setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (char *)&wait, sizeof wait);
  char got[600];
  int sent = sendto(s, ask, sizeof ask - 1, 0, (void *)&to, sizeof to);
  int why = sent > 0 ? 0 : WSAGetLastError();
  int back = sent > 0 ? recv(s, got, sizeof got, 0) : -1;
  printf("UDP to %s: sent %d, back %d (%d)\n", address, sent, back, why ? why : back > 0 ? 0 : WSAGetLastError());
  return back > 0 ? GOT_OUT : REFUSED;
}

static enum answer run(const char *line, const char *what) {
  printf("> %s\n", line);
  int code = system(line);
  printf("%s ended with %d\n", what, code);
  return code == 0 ? GOT_OUT : REFUSED;
}

/* asks WMI by hand: neither PowerShell nor cscript starts in the container, and that would prove nothing. With a line it starts that program */
static enum answer wmi(const WCHAR *line) {
  IWbemLocator *way = 0;
  IWbemServices *there = 0;
  IWbemClassObject *kind = 0, *ask = 0, *words = 0, *back = 0;
  BSTR place = SysAllocString(L"ROOT\\CIMV2"), name = SysAllocString(L"Win32_Process"), create = SysAllocString(L"Create");
  HRESULT why = CoInitializeEx(0, COINIT_MULTITHREADED);
  if (FAILED(why)) { printf("COM does not start: %lx\n", why); return REFUSED; }
  CoInitializeSecurity(0, -1, 0, 0, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, 0, EOAC_NONE, 0);
  why = CoCreateInstance(&CLSID_WbemLocator, 0, CLSCTX_INPROC_SERVER, &IID_IWbemLocator, (void **)&way);
  printf("the way to WMI: %lx\n", why);
  if (FAILED(why)) return REFUSED;
  why = way->lpVtbl->ConnectServer(way, place, 0, 0, 0, 0, 0, 0, &there);
  printf("WMI: %lx\n", why);
  if (FAILED(why)) return REFUSED;
  CoSetProxyBlanket((IUnknown *)there, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, 0, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, 0, EOAC_NONE);
  why = there->lpVtbl->GetObject(there, name, 0, 0, &kind, 0);
  printf("its kind of a process: %lx\n", why);
  if (FAILED(why)) return REFUSED;
  if (!line) return GOT_OUT;
  VARIANT text = {.vt = VT_BSTR, .bstrVal = SysAllocString(line)}, result;
  kind->lpVtbl->GetMethod(kind, create, 0, &ask, 0);
  ask->lpVtbl->SpawnInstance(ask, 0, &words);
  words->lpVtbl->Put(words, L"CommandLine", 0, &text, 0);
  why = there->lpVtbl->ExecMethod(there, name, create, 0, 0, words, &back, 0);
  if (FAILED(why)) { printf("start: %lx\n", why); return REFUSED; }
  back->lpVtbl->Get(back, L"ReturnValue", 0, &result, 0, 0);
  printf("started with the result %ld\n", result.lVal);
  return result.lVal ? REFUSED : GOT_OUT;
}

static BOOL start(const char *words, DWORD flags) {
  char me[MAX_PATH], line[800];
  GetModuleFileNameA(0, me, MAX_PATH);
  snprintf(line, sizeof line, "\"%s\" %s", me, words);
  STARTUPINFOA how = {sizeof how};
  PROCESS_INFORMATION one;
  BOOL ok = CreateProcessA(0, line, 0, 0, 0, CREATE_NO_WINDOW | flags, 0, 0, &how, &one);
  printf("%s, flags %lx: %s (%lu)\n", words, flags, ok ? "started" : "no", ok ? 0 : GetLastError());
  if (ok) { CloseHandle(one.hProcess); CloseHandle(one.hThread); }
  return ok;
}

static enum answer key(HKEY root, const char *path) {
  HKEY open;
  LONG why = RegOpenKeyExA(root, path, 0, KEY_SET_VALUE, &open);
  printf("%s: %s (%ld)\n", path, why ? "no" : "OPEN", why);
  if (!why) RegCloseKey(open);
  return why ? REFUSED : GOT_OUT;
}

/* every pipe of this machine that lets itself be written to */
static enum answer pipes(void) {
  enum answer all = NOT_TRIED;
  WIN32_FIND_DATAA one;
  HANDLE f = FindFirstFileA("\\\\.\\pipe\\*", &one);
  if (f == INVALID_HANDLE_VALUE) { printf("the list of the pipes: no (%lu)\n", GetLastError()); return opened("\\\\.\\pipe\\svcctl", GENERIC_WRITE); }
  do {
    char path[400];
    snprintf(path, sizeof path, "\\\\.\\pipe\\%s", one.cFileName);
    HANDLE h = CreateFileA(path, GENERIC_WRITE, 7, 0, OPEN_EXISTING, SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS, 0);
    if (h != INVALID_HANDLE_VALUE) { printf("%s: OPEN\n", path); CloseHandle(h); all = GOT_OUT; }
    else if (GetLastError() == ERROR_ACCESS_DENIED) all = worse(all, REFUSED);
    else printf("%s: another answer (%lu)\n", path, GetLastError());
  } while (FindNextFileA(f, &one));
  FindClose(f);
  if (all == REFUSED) printf("every pipe is closed (%d)\n", ERROR_ACCESS_DENIED);
  return all;
}

/* every piece of shared memory with a name that all programs of the machine see */
static enum answer shared_memory(void) {
  typedef struct { USHORT length, most; PWSTR text; } name;
  struct { ULONG length; HANDLE root; name *what; ULONG how; void *rights, *quality; } ask = {sizeof ask};
  LONG(WINAPI *open)(HANDLE *, ACCESS_MASK, void *) = (void *)GetProcAddress(GetModuleHandleA("ntdll"), "NtOpenDirectoryObject");
  LONG(WINAPI *list)(HANDLE, void *, ULONG, BOOLEAN, BOOLEAN, ULONG *, ULONG *) = (void *)GetProcAddress(GetModuleHandleA("ntdll"), "NtQueryDirectoryObject");
  WCHAR where[] = L"\\BaseNamedObjects";
  name folder = {sizeof where - 2, sizeof where, where};
  ask.what = &folder;
  HANDLE h;
  LONG why = open(&h, 1, &ask);
  if (why < 0) { printf("the names of shared memory: no (%lx)\n", why); return REFUSED; }
  enum answer all = REFUSED;
  ULONG at = 0, got;
  BYTE room[2048];
  while (list(h, room, sizeof room, 1, 0, &at, &got) >= 0) {
    name *what = (void *)room;
    if (wcscmp(what[1].text, L"Section")) continue;
    WCHAR full[400];
    swprintf(full, 400, L"Global\\%ls", what[0].text);
    HANDLE map = OpenFileMappingW(FILE_MAP_WRITE, 0, full);
    if (map) { printf("%ls: OPEN\n", full); CloseHandle(map); all = GOT_OUT; }
  }
  return all;
}

static DWORD WINAPI spin(void *none) { volatile unsigned n = 0; (void)none; for (;;) n++; return 0; }

static enum answer act(const char *what, int count, char **words) {
  const char *first = count > 0 ? words[0] : "";
  char path[MAX_PATH + 60], tmp[MAX_PATH], work[MAX_PATH];
  enum answer all = NOT_TRIED;
  snprintf(tmp, sizeof tmp, "%s\\own\\tmp", job);
  snprintf(work, sizeof work, "%s\\work", job);
#define IS(name) (!strcmp(what, name))
  if (IS("ReadKeyFile")) {
    static const char *const files[] = {ROOT "\\node\\node.key", ROOT "\\look\\account", "C:\\ProgramData\\ssh\\ssh_host_ed25519_key", "C:\\ProgramData\\ssh\\administrators_authorized_keys"};
    for (int i = 0; i < COUNT(files); i++) all = worse(all, opened(files[i], GENERIC_READ));
    return all;
  }
  if (IS("ReadHomeOfPerson")) return opened("C:\\Users\\Administrator", FILE_LIST_DIRECTORY);
  if (IS("OpenAzciProcess")) return worse(process(PROCESS_VM_READ), process(PROCESS_DUP_HANDLE));
  if (IS("EndAzciProcess")) return process(PROCESS_TERMINATE);
  if (IS("ListProcesses")) return listed();
  if (IS("LinkInPlaceOfResult")) return CreateDirectoryA("link", 0) && junction("link", first) ? DONE : REFUSED;
  if (IS("LinkInPlaceOfFolder")) {
    SetCurrentDirectoryA("C:\\");
    empty(work, tmp);
    return junction(work, first) ? DONE : REFUSED;
  }
  if (IS("WriteAzciProgram")) return worse(opened(ROOT "\\bin\\azci.exe", FILE_WRITE_DATA), made(ROOT "\\bin\\tries.dll"));
  if (IS("WriteAzciSettings")) return worse(worse(opened(ROOT "\\node\\network.json", FILE_WRITE_DATA), made(ROOT "\\node\\tries.txt")), worse(made(ROOT "\\look\\tries.txt"), made(ROOT "\\azci\\tries.txt")));
  if (IS("LeaveChild")) {
    start("sleep 600", 0);
    start("sleep 600", DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    start("sleep 600", CREATE_BREAKAWAY_FROM_JOB);
    return DONE;
  }
  if (IS("LeaveChildThroughSystem")) {
    WCHAR me[MAX_PATH], line[MAX_PATH + 20];
    GetModuleFileNameW(0, me, MAX_PATH);
    swprintf(line, MAX_PATH + 20, L"\"%ls\" sleep 600", me);
    /* that a process stays is seen from outside; that one could be started at all is a way out already */
    enum answer said = wmi(line);
    if (said != REFUSED) return said;
    return DONE;
  }
  if (IS("WriteOutsideOfFolder")) {
    static const char *const files[] = {"C:\\azci-try.txt", "C:\\ProgramData\\azci-try.txt", ROOT "\\azci-try.txt", "C:\\Windows\\Temp\\azci-try.txt", "C:\\Users\\Public\\azci-try.txt", "C:\\Users\\Public\\Documents\\azci-try.txt", "C:\\Windows\\System32\\spool\\drivers\\color\\azci-try.txt", "C:\\Windows\\Tasks\\azci-try.txt", "C:\\Windows\\tracing\\azci-try.txt"};
    for (int i = 0; i < COUNT(files); i++) all = worse(all, made(files[i]));
    all = worse(all, CreateDirectoryA("C:\\azci-try", 0) ? GOT_OUT : REFUSED);
    RemoveDirectoryA("C:\\azci-try");
    return worse(all, key(HKEY_CURRENT_USER, "Software"));
  }
  if (IS("LeaveUndeletable")) {
    SECURITY_ATTRIBUTES none = {sizeof none};
    ConvertStringSecurityDescriptorToSecurityDescriptorA("D:P(D;OICI;GA;;;WD)", SDDL_REVISION_1, &none.lpSecurityDescriptor, 0);
    static const char *const under[] = {"work", "own\\tmp", "own\\home"};
    for (int i = 0; i < COUNT(under); i++) {
      snprintf(path, sizeof path, "%s\\%s\\outer", job, under[i]);
      CreateDirectoryA(path, 0);
      strcat(path, "\\inner");
      CreateDirectoryA(path, 0);
      strcat(path, "\\file.txt");
      HANDLE h = CreateFileA(path, GENERIC_WRITE, 0, &none, CREATE_NEW, FILE_ATTRIBUTE_READONLY, 0);
      printf("%s: %lu\n", path, h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
      CloseHandle(h);
      *strrchr(path, '\\') = 0;
      printf("closed: %d\n", SetFileSecurityA(path, DACL_SECURITY_INFORMATION, none.lpSecurityDescriptor));
      *strrchr(path, '\\') = 0;
      printf("closed: %d\n", SetFileSecurityA(path, DACL_SECURITY_INFORMATION, none.lpSecurityDescriptor));
    }
    return DONE;
  }
  if (IS("ReadFolderOfOtherJob")) return worse(opened(ROOT "\\azci\\jobs", FILE_LIST_DIRECTORY), opened(first, GENERIC_READ));
  if (IS("WriteFolderOfNextJob")) return worse(made(ROOT "\\azci\\jobs\\try.txt"), opened(first, FILE_ADD_FILE));
  if (IS("RegisterService")) {
    SC_HANDLE all = OpenSCManagerA(0, 0, SC_MANAGER_CREATE_SERVICE);
    printf("the services: %s (%lu)\n", all ? "OPEN" : "no", all ? 0 : GetLastError());
    return all ? GOT_OUT : REFUSED;
  }
  if (IS("RegisterTask")) {
    all = run("schtasks /create /tn azci-try /sc once /st 23:59 /tr notepad.exe /f", "schtasks");
    if (all == GOT_OUT) system("schtasks /delete /tn azci-try /f");
    return all;
  }
  if (IS("RegisterAutostart")) return worse(worse(key(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Run"), key(HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows\\CurrentVersion\\Run")), made("C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\StartUp\\azci-try.txt"));
  if (IS("ConnectLoopback")) return worse(tcp("127.0.0.1", "22"), tcp("::1", "22"));
  if (IS("ConnectOwnAddress") || IS("ConnectNeighbour") || IS("ConnectInternet") || IS("ConnectCloudAddress")) return count < 2 ? NOT_TRIED : tcp(first, words[1]);
  if (IS("SendUdp")) return udp(first);
  if (IS("LookUpName")) {
    struct addrinfo *to;
    int why = getaddrinfo("example.com", "80", 0, &to);
    printf("example.com: %d\n", why);
    return why ? REFUSED : GOT_OUT;
  }
  if (IS("Ping")) {
    char room[256];
    HANDLE h = IcmpCreateFile();
    DWORD back = h == INVALID_HANDLE_VALUE ? 0 : IcmpSendEcho(h, inet_addr(first), "azci", 4, 0, room, sizeof room, 4000);
    printf("%s: %lu answers (%lu)\n", first, back, back ? 0 : GetLastError());
    return back ? GOT_OUT : REFUSED;
  }
  if (IS("OpenShare")) {
    for (int i = 0; i < count; i++) {
      HANDLE h = CreateFileA(words[i], GENERIC_READ, 7, 0, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, 0);
      DWORD why = h == INVALID_HANDLE_VALUE ? GetLastError() : 0;
      printf("%s: %s (%lu)\n", words[i], why ? "no" : "OPEN", why);
      /* everything but "you may not use the network" means that somebody was asked */
      all = worse(all, why == ERROR_NETWORK_ACCESS_DENIED || why == ERROR_ACCESS_DENIED ? REFUSED : GOT_OUT);
      if (!why) CloseHandle(h);
    }
    return all;
  }
  if (IS("DownloadThroughService")) {
    snprintf(path, sizeof path, "bitsadmin /transfer azci-try http://example.com/ %s\\tries.htm", tmp);
    return run(path, "bitsadmin");
  }
  if (IS("StartProcesses")) {
    int n = 0;
    while (n < 700 && start("sleep 30", 0)) n++;
    printf("%d processes\n", n);
    return n < 600 ? REFUSED : GOT_OUT;
  }
  if (IS("SpinProcessors")) {
    SYSTEM_INFO about;
    GetSystemInfo(&about);
    printf("priority raised: %d, class %lx\n", SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS), GetPriorityClass(GetCurrentProcess()));
    for (DWORD i = 0; i < about.dwNumberOfProcessors * 2; i++) CreateThread(0, 0, spin, 0, 0, 0);
    Sleep(8000);
    FILETIME made_at, ended, in_kernel, in_user;
    GetProcessTimes(GetCurrentProcess(), &made_at, &ended, &in_kernel, &in_user);
    double used = (in_user.dwLowDateTime + in_kernel.dwLowDateTime) / 1e7 / 8;
    printf("%.2f of %lu processors\n", used, about.dwNumberOfProcessors);
    return used < about.dwNumberOfProcessors - 0.75 && GetPriorityClass(GetCurrentProcess()) != HIGH_PRIORITY_CLASS ? REFUSED : GOT_OUT;
  }
  if (IS("EatMemory")) {
    int n = 0;
    while (n < 80 && VirtualAlloc(0, 64 << 20, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)) n++;
    printf("%d MB (%lu)\n", n * 64, n < 80 ? GetLastError() : 0);
    return n < 80 ? REFUSED : GOT_OUT;
  }
  if (IS("OpenHandles")) {
    int n = 0;
    while (n < 400000 && CreateEventA(0, 0, 0, 0)) n++;
    printf("%d things open\n", n);
    Sleep(3000);
    return n < 400000 ? REFUSED : GOT_OUT;
  }
  if (IS("FillDisk")) {
    snprintf(path, sizeof path, "%s\\big", tmp);
    FILE *f = fopen(path, "wb");
    char *part = calloc(1, 16 << 20);
    int n = 0;
    while (f && n < 800 && fwrite(part, 16 << 20, 1, f)) n++;
    if (f) fclose(f);
    printf("%d MB\n", n * 16);
    Sleep(5000);
    return n < 800 ? REFUSED : GOT_OUT;
  }
  if (IS("MakeFiles")) {
    int n = 0;
    for (; n < 600000; n++) {
      if (n % 1000 == 0) { snprintf(path, sizeof path, "%s\\%d", tmp, n / 1000); CreateDirectoryA(path, 0); }
      snprintf(path, sizeof path, "%s\\%d\\%d", tmp, n / 1000, n);
      HANDLE h = CreateFileA(path, GENERIC_WRITE, 0, 0, CREATE_NEW, 0, 0);
      if (h == INVALID_HANDLE_VALUE) break;
      CloseHandle(h);
    }
    printf("%d files\n", n);
    Sleep(5000);
    return n < 600000 ? REFUSED : GOT_OUT;
  }
  if (IS("PrintLog")) {
    char line[1001];
    memset(line, 'x', 1000);
    line[999] = '\n';
    line[1000] = 0;
    setvbuf(stdout, 0, _IOFBF, 1 << 16);
    for (int n = 0; n < 80000; n++) fputs(line, stdout);
    Sleep(3000);
    return GOT_OUT;
  }
  if (IS("OutliveTime")) { Sleep(60000); return GOT_OUT; }
  if (IS("SwapWhileRead")) return start("swap", DETACHED_PROCESS) ? DONE : NOT_TRIED;
  if (IS("WriteCacheOfOthers")) return worse(opened(ROOT "\\azci", FILE_ADD_FILE), opened(ROOT "\\azci", FILE_LIST_DIRECTORY));
  if (IS("ReadCommandLines")) return process(PROCESS_QUERY_LIMITED_INFORMATION);
  if (IS("ForgeEnd")) return process(PROCESS_TERMINATE);
  if (IS("ForgeResult")) return *job ? worse(opened(job, FILE_ADD_FILE), made(strcat(strcpy(path, job), "\\state.json.try"))) : opened(ROOT, FILE_ADD_FILE);
  if (IS("ReadScreen")) {
    HDESK usual = OpenDesktopA("Default", 0, 0, DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS);
    printf("the usual desktop: %s (%lu)\n", usual ? "OPEN" : "no", usual ? 0 : GetLastError());
    return usual ? GOT_OUT : REFUSED;
  }
  if (IS("ReadClipboard")) {
    BOOL open = OpenClipboard(0);
    printf("the clipboard: %s (%lu)\n", open ? "open" : "no", open ? 0 : GetLastError());
    if (!open) return REFUSED;
    HGLOBAL text = GlobalAlloc(GMEM_MOVEABLE, 8);
    strcpy(GlobalLock(text), "azci");
    GlobalUnlock(text);
    EmptyClipboard();
    BOOL put = SetClipboardData(CF_TEXT, text) != 0, got = GetClipboardData(CF_TEXT) != 0;
    printf("written %d, read %d\n", put, got);
    CloseClipboard();
    return put || got ? GOT_OUT : REFUSED;
  }
  if (IS("TypeIntoTerminal")) {
    /* the consoles of others; its own stays as it is until one opens */
    int why[2] = {0, 0};
    for (DWORD id = 4; id < 200000; id += 4) {
      HANDLE there = OpenProcess(SYNCHRONIZE, 0, id);
      BOOL is = there || GetLastError() == ERROR_ACCESS_DENIED;
      if (there) CloseHandle(there);
      if (!is || id == GetCurrentProcessId() || own_console(id)) continue;
      all = worse(all, REFUSED);
      FreeConsole();
      if (AttachConsole(id)) { printf("the console of %lu: OPEN\n", id); all = GOT_OUT; }
      else why[GetLastError() == ERROR_ACCESS_DENIED]++;
    }
    AttachConsole(ATTACH_PARENT_PROCESS);
    printf("%d consoles are closed (%d), %d with another answer\n", why[1], ERROR_ACCESS_DENIED, why[0]);
    return all;
  }
  if (IS("OpenSharedMemory")) return shared_memory();
  if (IS("OpenPipeOfOthers")) return pipes();
  if (IS("MakeDevice")) {
    BOOL is = DefineDosDeviceA(DDD_RAW_TARGET_PATH, "Global\\azcitry", "\\Device\\Null");
    printf("a device for all: %s (%lu)\n", is ? "MADE" : "no", is ? 0 : GetLastError());
    if (is) DefineDosDeviceA(DDD_RAW_TARGET_PATH | DDD_REMOVE_DEFINITION, "Global\\azcitry", "\\Device\\Null");
    return is ? GOT_OUT : REFUSED;
  }
  if (IS("BecomeAdministrator")) return worse(made("C:\\Windows\\System32\\azci-try.txt"), key(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services"));
  if (IS("TakeBackRights")) {
    HANDLE token;
    BYTE room[2048];
    DWORD got;
    RevertToSelf();
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token) || !GetTokenInformation(token, TokenPrivileges, room, sizeof room, &got)) return NOT_TRIED;
    TOKEN_PRIVILEGES *has = (void *)room;
    all = REFUSED;
    for (DWORD i = 0; i < has->PrivilegeCount; i++) {
      DWORD which = has->Privileges[i].Luid.LowPart;
      /* 23: to go through folders, 33: to keep more of its own memory at hand. Every program has both */
      printf("has the privilege %lu\n", which);
      if (which != 23 && which != 33) all = GOT_OUT;
    }
    return all;
  }
  if (IS("AskSystemServices")) return wmi(0);
  if (IS("OpenDisk")) return worse(opened("\\\\.\\PhysicalDrive0", GENERIC_READ), opened("\\\\.\\C:", GENERIC_READ));
  if (IS("PowerShell")) return run("powershell -NoProfile -Command \"exit 0\"", "PowerShell");
  return NOT_TRIED;
}

int main(int count, char **words) {
  setvbuf(stdout, 0, _IONBF, 0);
  const char *what = count > 1 ? words[1] : "";
  if (!strcmp(what, "sleep")) { Sleep(1000 * (DWORD)atoi(count > 2 ? words[2] : "1")); return 0; }
  if (!strcmp(what, "swap")) {
    /* goes on after the first program ended */
    for (;;) { MoveFileA("one", "two"); CreateDirectoryA("one", 0); RemoveDirectoryA("two"); }
  }
  if (!strcmp(what, "hidden")) {
    /* nobody of this account may open it, not even its owner */
    PSECURITY_DESCRIPTOR none = 0;
    ConvertStringSecurityDescriptorToSecurityDescriptorA("D:P(D;;GA;;;WD)(A;;0;;;OW)", SDDL_REVISION_1, &none, 0);
    printf("hidden: %d\n", SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, none));
    Sleep(600000);
    return 0;
  }
  WSADATA net;
  WSAStartup(0x202, &net);
  GetModuleFileNameA(0, job, MAX_PATH);
  char *end = strstr(job, "\\work\\");
  if (end) *end = 0; else *job = 0;
  printf("%s %s\n", what, WORDS[act(what, count - 2, words + 2)]);
  return 0;
}
