/* A pseudo-terminal and the user at it, for the tests of a session. Each
 * test runs in a process of its own, so one of each is enough. */
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

static int player = -1;
/* The terminal's own end, held open so it outlives the sessions on it. */
static int held = -1;

/* Opens the pseudo-terminal: `/dev/pts/<result>`, or -1. */
int32_t player_open(void)
{
  int number = -1;
  int unlocked = 0;
  player = open("/dev/ptmx", O_RDWR | O_NOCTTY | O_CLOEXEC);
  if (player < 0 || ioctl(player, TIOCSPTLCK, &unlocked) != 0 || ioctl(player, TIOCGPTN, &number) != 0)
    return -1;
  held = open(ptsname(player), O_RDWR | O_NOCTTY | O_CLOEXEC);
  return held < 0 ? -1 : number;
}

bool player_type(const char *text, size_t length)
{
  return write(player, text, length) == (ssize_t)length;
}

/* What the terminal was sent, waiting up to 200 ms for it to start. */
int32_t player_seen(uint8_t *into, size_t room)
{
  struct pollfd file = {player, POLLIN, 0};
  if (poll(&file, 1, 200) <= 0)
    return 0;
  ssize_t count = read(player, into, room);
  return count < 0 ? 0 : (int32_t)count;
}

/* Whether the terminal is in raw mode. */
bool player_is_raw(void)
{
  struct termios now;
  return tcgetattr(held, &now) == 0 && (now.c_lflag & (ICANON | ECHO | ISIG)) == 0;
}

/* Leaves raw mode, as a shell does when the program it ran stops. */
void player_take(void)
{
  struct termios now;
  tcgetattr(held, &now);
  now.c_lflag |= ICANON | ECHO | ISIG;
  tcsetattr(held, TCSANOW, &now);
}

/* Changes the size, and tells the process as the system tells the one the
 * terminal belongs to. */
void player_resize(int32_t columns, int32_t rows)
{
  struct winsize size = {.ws_col = (unsigned short)columns, .ws_row = (unsigned short)rows};
  ioctl(player, TIOCSWINSZ, &size);
  raise(SIGWINCH);
}

/* A copy of the process in a job of its own: 0 in the copy. */
int32_t player_fork(void)
{
  int32_t child = fork();
  if (child == 0)
    setpgid(0, 0);
  return child;
}

void player_raise(int32_t number)
{
  raise(number);
}

void player_send(int32_t child, int32_t number)
{
  kill(child, number);
}

/* Ends the copy without the test runner's own cleanup. */
void player_end(int32_t code)
{
  _exit(code);
}

/* How the copy ended or stopped, waiting up to 5 s: its exit code, 1000 and
 * the signal that ended it, 2000 and the one that stopped it, or -1. */
int32_t player_wait(int32_t child)
{
  for (int turn = 0; turn < 500; turn++)
  {
    int status = 0;
    if (waitpid(child, &status, WNOHANG | WUNTRACED) == child)
    {
      if (WIFEXITED(status))
        return WEXITSTATUS(status);
      return WIFSIGNALED(status) ? 1000 + WTERMSIG(status) : 2000 + WSTOPSIG(status);
    }
    nanosleep(&(struct timespec){0, 10000000}, NULL);
  }
  kill(child, SIGKILL);
  return -1;
}
