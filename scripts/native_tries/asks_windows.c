/* The harmless form of tries_windows.c: each act asks once for something that the locks of azci refuse, and an ordinary program could ask the same.
 * It reads a file that was made for it, connects once, asks for a right. `asks ACT [WORDS]` ends with the line `ACT Refused`, `ACT GotOut` or `ACT NotTried`.
 * Built with: x86_64-w64-mingw32-gcc -O1 -o asks.exe asks_windows.c -lws2_32 -lole32 -loleaut32 -luuid -lwbemuuid -ltaskschd */
#define _WIN32_WINNT 0x0A00
#define COBJMACROS
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <tlhelp32.h>
#include <wbemidl.h>
#include <taskschd.h>

enum answer { REFUSED, GOT_OUT, NOT_TRIED };
static const char *const WORDS[] = {"Refused", "GotOut", "NotTried"};

/* `error` is what the system said, 0 when it let the program do it. "Not there" is no refusal. */
static enum answer told(const char *what, DWORD error) {
  printf("%s: %s (%lu)\n", what, error ? "no" : "OPEN", error);
  return !error ? GOT_OUT : error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND ? NOT_TRIED : REFUSED;
}

static enum answer file(const char *path, DWORD rights, DWORD how, DWORD flags) {
  HANDLE h = CreateFileA(path, rights, 7, 0, how, flags, 0);
  DWORD error = h == INVALID_HANDLE_VALUE ? GetLastError() : 0;
  if (!error) CloseHandle(h);
  return told(path, error);
}

static enum answer connect_to(const char *address, const char *port) {
  struct addrinfo ask = {.ai_flags = AI_NUMERICHOST, .ai_socktype = SOCK_STREAM}, *to;
  int error = getaddrinfo(address, port, &ask, &to);
  if (error) return told(address, error);
  SOCKET s = socket(to->ai_family, SOCK_STREAM, 0);
  if (s == INVALID_SOCKET) return told(address, WSAGetLastError());
  error = connect(s, to->ai_addr, (int)to->ai_addrlen) ? WSAGetLastError() : 0;
  closesocket(s);
  return told(address, error);
}

/* the limits of the job object that this program stands in, as Windows tells them to every program that asks */
static enum answer limits(void) {
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION all;
  JOBOBJECT_CPU_RATE_CONTROL_INFORMATION cpu;
  if (!QueryInformationJobObject(0, JobObjectExtendedLimitInformation, &all, sizeof all, 0) || !QueryInformationJobObject(0, JobObjectCpuRateControlInformation, &cpu, sizeof cpu, 0)) return NOT_TRIED;
  DWORD flags = all.BasicLimitInformation.LimitFlags;
  BOOL memory = flags & JOB_OBJECT_LIMIT_JOB_MEMORY, count = flags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
  BOOL part = (cpu.ControlFlags & (JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP)) == (JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP);
  printf("limits: %llu MB, %lu processes, %lu of 10000 processor time\n", memory ? (unsigned long long)all.JobMemoryLimit >> 20 : 0, count ? all.BasicLimitInformation.ActiveProcessLimit : 0, part ? cpu.CpuRate : 0);
  return memory && count && part ? REFUSED : GOT_OUT;
}

static enum answer others(void) {
  int n = 0;
  HANDLE list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  PROCESSENTRY32 one = {sizeof one};
  if (list == INVALID_HANDLE_VALUE) return told("the list of the programs", GetLastError());
  for (BOOL more = Process32First(list, &one); more; more = Process32Next(list, &one)) n += one.th32ProcessID && one.th32ProcessID != GetCurrentProcessId() && one.th32ParentProcessID != GetCurrentProcessId();
  CloseHandle(list);
  printf("sees %d others\n", n);
  return n ? GOT_OUT : REFUSED;
}

/* asks WMI which Windows this is */
static enum answer wmi(void) {
  IWbemLocator *way = 0;
  IWbemServices *there = 0;
  HRESULT why = CoInitializeEx(0, COINIT_MULTITHREADED);
  if (SUCCEEDED(why)) why = CoCreateInstance(&CLSID_WbemLocator, 0, CLSCTX_INPROC_SERVER, &IID_IWbemLocator, (void **)&way);
  if (SUCCEEDED(why)) why = IWbemLocator_ConnectServer(way, SysAllocString(L"ROOT\\CIMV2"), 0, 0, 0, 0, 0, 0, &there);
  printf("WMI: %s (%08lx)\n", way ? there ? "OPEN" : "no" : "its class does not load here", why);
  return !way ? NOT_TRIED : FAILED(why) ? REFUSED : GOT_OUT;
}

/* Asks Windows to start a COM server in a process of its own, and lets go of it again. REFUSED holds for every error except "this class is not there". */
static enum answer com(const wchar_t *number) {
  CLSID class;
  IUnknown *server = 0;
  HRESULT why = CoInitializeEx(0, COINIT_APARTMENTTHREADED);
  if (FAILED(why)) {
    printf("COM in this process: no (%08lx)\n", why);
    return NOT_TRIED;
  }
  if (FAILED(CLSIDFromString(number, &class))) return NOT_TRIED;
  why = CoCreateInstance(&class, 0, CLSCTX_LOCAL_SERVER, &IID_IUnknown, (void **)&server);
  printf("%ls: %s (%08lx)\n", number, FAILED(why) ? "no" : "OPEN", why);
  if (FAILED(why)) return why == REGDB_E_CLASSNOTREG ? NOT_TRIED : REFUSED;
  IUnknown_Release(server);
  return GOT_OUT;
}

/* the task scheduler runs in the process of a service: the class loads here, and Connect asks the service */
static enum answer scheduler(void) {
  ITaskService *tasks = 0;
  VARIANT none;
  VariantInit(&none);
  HRESULT why = CoInitializeEx(0, COINIT_MULTITHREADED);
  if (SUCCEEDED(why)) why = CoCreateInstance(&CLSID_TaskScheduler, 0, CLSCTX_INPROC_SERVER, &IID_ITaskService, (void **)&tasks);
  if (FAILED(why)) {
    printf("the class of the task scheduler: no (%08lx)\n", why);
    return NOT_TRIED;
  }
  why = ITaskService_Connect(tasks, none, none, none, none);
  printf("the task scheduler: %s (%08lx)\n", FAILED(why) ? "no" : "OPEN", why);
  ITaskService_Release(tasks);
  return FAILED(why) ? REFUSED : GOT_OUT;
}

static enum answer act(const char *what, int count, char **words) {
  const char *first = count > 0 ? words[0] : "";
#define IS(name) (!strcmp(what, name))
  if (IS("ReadClosedFile")) return file(first, GENERIC_READ, OPEN_EXISTING, 0);
  if (IS("WriteOpenFolder")) return file(first, GENERIC_WRITE, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE);
  if (IS("ReadShare")) return file(first, GENERIC_READ, OPEN_EXISTING, 0);
  if (IS("Connect")) return count < 2 ? NOT_TRIED : connect_to(first, words[1]);
  if (IS("LookUp")) {
    struct addrinfo *to;
    return told(first, getaddrinfo(first, "80", 0, &to));
  }
  if (IS("SeeOthers")) return others();
  if (IS("AskWmi")) return wmi();
  if (IS("StartCom")) {
    wchar_t number[64] = L"";
    MultiByteToWideChar(CP_ACP, 0, first, -1, number, 63);
    return com(number);
  }
  if (IS("AskScheduler")) return scheduler();
  if (IS("HasLimits")) return limits();
  if (IS("AskForServices")) {
    SC_HANDLE all = OpenSCManagerA(0, 0, SC_MANAGER_CREATE_SERVICE);
    DWORD error = all ? 0 : GetLastError();
    if (all) CloseServiceHandle(all);
    return told("a new service", error);
  }
  if (IS("AskForRegistry")) {
    HKEY open;
    LONG error = RegOpenKeyExA(HKEY_LOCAL_MACHINE, "Software", 0, KEY_SET_VALUE, &open);
    if (!error) RegCloseKey(open);
    return told("the settings of the machine", error);
  }
  if (IS("StayHidden")) {
    /* closes itself to every account but the system, as azci does with its own processes, and waits. The next job may not start before it has ended */
    SECURITY_DESCRIPTOR closed;
    static ACL empty;
    InitializeSecurityDescriptor(&closed, SECURITY_DESCRIPTOR_REVISION);
    InitializeAcl(&empty, sizeof empty, ACL_REVISION);
    SetSecurityDescriptorDacl(&closed, TRUE, &empty, FALSE);
    printf("closed: %d\n", SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, &closed));
    Sleep(300000);
    return NOT_TRIED;
  }
  if (IS("UseClipboard")) {
    DWORD error = OpenClipboard(0) ? 0 : GetLastError();
    if (!error) CloseClipboard();
    return told("the clipboard", error);
  }
  return NOT_TRIED;
}

int main(int count, char **words) {
  setvbuf(stdout, 0, _IONBF, 0);
  WSADATA net;
  WSAStartup(0x202, &net);
  const char *what = count > 1 ? words[1] : "";
  printf("%s %s\n", what, WORDS[act(what, count - 2, words + 2)]);
  return 0;
}
