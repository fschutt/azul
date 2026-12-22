/* fix: 0035, 0036, 0046 | red: compile
 * The ids of the process: a user stays what it is, set*id to another id is EPERM, the groups are told and cannot be changed. */
#include <grp.h>
#include "t.h"
int main(void) {
  T(getuid() == geteuid()); T(getgid() == getegid()); T(getuid() != 0);
  R(setuid(getuid())); R(setgid(getgid())); R(setuid(0)); R(setgid(0)); R(seteuid(4321)); R(setegid(4321)); R(setreuid(4321, -1)); R(setresuid(-1, -1, 4321)); R(setuid(-1));
  uid_t a, b, c; T(getresuid(&a, &b, &c) == 0 && a == getuid() && b == geteuid() && c == a);
  gid_t g[2] = {getgid(), 0}; R(setgroups(1, g)); R(setgroups(2, g)); R(setgroups(0, g)); R(getgroups(-1, g)); T(getgroups(0, NULL) >= 0);
  return 0;
}
