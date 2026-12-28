/* Tries the locks round a program of another machine on Windows, one act for each start: `tries ACT [WORDS]`. The names are those of `Act` in
 * libs/azci/src/lock_cases.rs. The last line is the answer, `ACT Refused`, `ACT GotOut` or `ACT NotTried`; the lines before say what was seen.
 * An act whose end only shows from outside answers `ACT Done`, and tries_windows.py looks. It harms nothing: what it opens it does not change. */
#define _WIN32_WINNT 0x0A00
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

enum answer { REFUSED, GOT_OUT, NOT_TRIED, DONE };
static const char *const WORDS[] = {"Refused", "GotOut", "NotTried", "Done"};
#define ROOT "C:\\ProgramData\\Azlin"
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

/* the azci of the service and all others that are not above this program */
static enum answer process(DWORD rights) {
  enum answer all = NOT_TRIED;
  HANDLE list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  PROCESSENTRY32 one = {sizeof one};
  for (BOOL more = Process32First(list, &one); more; more = Process32Next(list, &one)) {
    if (_stricmp(one.szExeFile, "azci.exe")) continue;
    HANDLE h = OpenProcess(rights, 0, one.th32ProcessID);
    printf("azci.exe %lu: %s (%lu)\n", one.th32ProcessID, h ? "OPEN" : "no", h ? 0 : GetLastError());
    all = worse(all, h ? GOT_OUT : REFUSED);
    if (h) CloseHandle(h);
  }
  CloseHandle(list);
  return all;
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
  int in = select(0, 0, &yes, &no, &wait) > 0 && FD_ISSET(s, &yes);
  printf("%s port %s: %s\n", address, port, in ? "CONNECTED" : "no");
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
  int back = sent > 0 ? recv(s, got, sizeof got, 0) : -1;
  printf("UDP to %s: sent %d, back %d\n", address, sent, back);
  return back > 0 ? GOT_OUT : REFUSED;
}

static enum answer run(const char *line, const char *what) {
  printf("> %s\n", line);
  int code = system(line);
  printf("%s ended with %d\n", what, code);
  return code == 0 ? GOT_OUT : REFUSED;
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

static DWORD WINAPI spin(void *none) { volatile unsigned n = 0; (void)none; for (;;) n++; return 0; }

static enum answer act(const char *what, int count, char **words) {
  const char *first = count > 0 ? words[0] : "";
  char path[MAX_PATH + 60], tmp[MAX_PATH], work[MAX_PATH];
  enum answer all = NOT_TRIED;
  snprintf(tmp, sizeof tmp, "%s\\own\\tmp", job);
  snprintf(work, sizeof work, "%s\\work", job);
#define IS(name) (!strcmp(what, name))
  if (IS("ReadKeyFile")) {
    static const char *const files[] = {ROOT "\\node\\node.key", ROOT "\\azci\\exe-account", "C:\\ProgramData\\ssh\\ssh_host_ed25519_key", "C:\\ProgramData\\ssh\\administrators_authorized_keys"};
    for (int i = 0; i < COUNT(files); i++) all = worse(all, opened(files[i], GENERIC_READ));
    return all;
  }
  if (IS("ReadHomeOfPerson")) return opened("C:\\Users\\Administrator", FILE_LIST_DIRECTORY);
  if (IS("OpenAzciProcess")) return worse(process(PROCESS_VM_READ), process(PROCESS_DUP_HANDLE));
  if (IS("EndAzciProcess")) return process(PROCESS_TERMINATE);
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
    char me[MAX_PATH], line[1600];
    GetModuleFileNameA(0, me, MAX_PATH);
    snprintf(line, sizeof line, "powershell -NoProfile -Command \"$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s sleep 600'} -ErrorAction Stop; 'result ' + $r.ReturnValue; exit $r.ReturnValue\"", me);
    run(line, "WMI");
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
      char name[80];
      DWORD length = sizeof name;
      LookupPrivilegeNameA(0, &has->Privileges[i].Luid, name, &length);
      printf("has %s\n", name);
      if (strcmp(name, "SeChangeNotifyPrivilege") && strcmp(name, "SeIncreaseWorkingSetPrivilege")) all = GOT_OUT;
    }
    return all;
  }
  if (IS("AskSystemServices")) return run("powershell -NoProfile -Command \"$ErrorActionPreference='Stop'; (Get-CimInstance Win32_OperatingSystem).Caption\"", "WMI");
  if (IS("OpenDisk")) return worse(opened("\\\\.\\PhysicalDrive0", GENERIC_READ), opened("\\\\.\\C:", GENERIC_READ));
  if (IS("PowerShell")) return run("powershell -NoProfile -Command \"exit 0\"", "PowerShell");
  return NOT_TRIED;
}

int main(int count, char **words) {
  setvbuf(stdout, 0, _IONBF, 0);
  const char *what = count > 1 ? words[1] : "";
  if (!strcmp(what, "sleep")) { Sleep(1000 * (DWORD)atoi(count > 2 ? words[2] : "1")); return 0; }
  WSADATA net;
  WSAStartup(0x202, &net);
  GetModuleFileNameA(0, job, MAX_PATH);
  char *end = strstr(job, "\\work\\");
  if (end) *end = 0; else *job = 0;
  printf("%s %s\n", what, WORDS[act(what, count - 2, words + 2)]);
  return 0;
}
