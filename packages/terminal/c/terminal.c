/* The system calls of the package `terminal` (Linux). Every function that
 * can fail gives the system's error number, negated. */
#define _GNU_SOURCE

#include <stdbool.h>
#include <unistd.h>

bool struck_terminal_is_output(void)
{
  return isatty(STDOUT_FILENO) == 1;
}
