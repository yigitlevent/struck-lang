/* The system calls of the package `terminal` (Linux). Every function that
 * can fail gives the system's error number, negated.
 *
 * One session is open at a time, so its state is static, which lets a signal
 * handler give the terminal back. A handler calls only what may be called in
 * one: `write`, `tcsetattr`, `tcflush`, `sigaction` and `raise`. */
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

#define SEQUENCE_ROOM 256

static int terminal = -1;
/* A byte written to `wake[1]` ends the wait of a read. */
static int wake[2] = {-1, -1};
static struct termios saved;
static struct termios raw;
static char turn_on[SEQUENCE_ROOM];
static char turn_off[SEQUENCE_ROOM];
static size_t on_length;
static size_t off_length;
static volatile sig_atomic_t entered;

/* The signals that end the process, which give the terminal back first, then
 * the two a session listens to. */
static const int signals[] = {SIGTERM, SIGHUP, SIGINT, SIGABRT, SIGWINCH, SIGCONT};
#define SIGNALS (sizeof signals / sizeof signals[0])
#define ENDING 4
static struct sigaction before[SIGNALS];

static int32_t write_all(const char *text, size_t length)
{
  while (length > 0)
  {
    ssize_t written = write(terminal, text, length);
    if (written < 0)
    {
      if (errno == EINTR)
        continue;
      return -errno;
    }
    text += written;
    length -= (size_t)written;
  }
  return 0;
}

static int32_t enter(void)
{
  if (tcsetattr(terminal, TCSANOW, &raw) != 0)
    return -errno;
  entered = 1;
  return write_all(turn_on, on_length);
}

static void leave(void)
{
  if (!entered)
    return;
  entered = 0;
  write_all(turn_off, off_length);
  /* What the user typed at the session isn't for the shell. */
  tcflush(terminal, TCIFLUSH);
  tcsetattr(terminal, TCSANOW, &saved);
}

static void on_ending(int number)
{
  leave();
  for (size_t index = 0; index < ENDING; index++)
    if (signals[index] == number)
      sigaction(number, &before[index], NULL);
  /* Held back until this handler returns, then handled as it was before. */
  raise(number);
}

static void on_wake(int number)
{
  int kept = errno;
  /* Whoever had the terminal while the process was stopped may have changed
   * it. */
  if (number == SIGCONT)
    enter();
  ssize_t written = write(wake[1], "", 1);
  (void)written;
  errno = kept;
}

static void close_files(void)
{
  close(terminal);
  close(wake[0]);
  close(wake[1]);
  terminal = wake[0] = wake[1] = -1;
}

bool struck_terminal_is_output(void)
{
  return isatty(STDOUT_FILENO) == 1;
}

int32_t struck_terminal_open(const char *path, size_t path_length, const char *on, size_t on_size, const char *off, size_t off_size)
{
  char name[4096];
  if (terminal >= 0)
    return -EEXIST;
  if (path_length >= sizeof name || on_size > SEQUENCE_ROOM || off_size > SEQUENCE_ROOM)
    return -ENAMETOOLONG;
  memcpy(name, path, path_length);
  name[path_length] = 0;
  terminal = open(name, O_RDWR | O_CLOEXEC | O_NOCTTY);
  if (terminal < 0)
    return -errno;
  if (tcgetattr(terminal, &saved) != 0 || pipe2(wake, O_CLOEXEC | O_NONBLOCK) != 0)
  {
    int32_t failed = -errno;
    close_files();
    return failed;
  }
  raw = saved;
  cfmakeraw(&raw);
  raw.c_cc[VMIN] = 1;
  raw.c_cc[VTIME] = 0;
  memcpy(turn_on, on, on_size);
  memcpy(turn_off, off, off_size);
  on_length = on_size;
  off_length = off_size;

  for (size_t index = 0; index < SIGNALS; index++)
  {
    struct sigaction action;
    memset(&action, 0, sizeof action);
    sigfillset(&action.sa_mask);
    action.sa_flags = SA_RESTART;
    action.sa_handler = index < ENDING ? on_ending : on_wake;
    sigaction(signals[index], NULL, &before[index]);
    /* A program started to outlive its terminal (`nohup`) still does. */
    if (index >= ENDING || before[index].sa_handler != SIG_IGN)
      sigaction(signals[index], &action, NULL);
  }
  int32_t failed = enter();
  if (failed != 0)
  {
    for (size_t index = 0; index < SIGNALS; index++)
      sigaction(signals[index], &before[index], NULL);
    leave();
    close_files();
  }
  return failed;
}

void struck_terminal_close(void)
{
  if (terminal < 0)
    return;
  leave();
  for (size_t index = 0; index < SIGNALS; index++)
    sigaction(signals[index], &before[index], NULL);
  close_files();
}

static int64_t now_millis(void)
{
  struct timespec now;
  clock_gettime(CLOCK_MONOTONIC, &now);
  return (int64_t)now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

/* Waits up to `limit` milliseconds: the count of bytes read, 0 when the time
 * ran out, or INT32_MIN when the terminal's size may have changed. */
int32_t struck_terminal_read(uint8_t *into, size_t room, int64_t limit)
{
  if (terminal < 0)
    return -EBADF;
  int64_t end = now_millis() + limit;
  for (;;)
  {
    int64_t left = end - now_millis();
    if (left < 0)
      left = 0;
    struct pollfd files[2] = {{terminal, POLLIN, 0}, {wake[0], POLLIN, 0}};
    int ready = poll(files, 2, left > INT32_MAX ? INT32_MAX : (int)left);
    if (ready < 0 && errno != EINTR)
      return -errno;
    if (ready < 0)
      continue;
    if (ready == 0)
    {
      if (end > now_millis())
        continue;
      return 0;
    }
    if (files[1].revents != 0)
    {
      char bytes[64];
      while (read(wake[0], bytes, sizeof bytes) > 0)
        ;
      return INT32_MIN;
    }
    ssize_t count = read(terminal, into, room);
    if (count > 0)
      return (int32_t)count;
    if (count == 0)
      return -EIO;
    if (errno != EINTR)
      return -errno;
  }
}

/* Columns in the high half and rows in the low, 0 when not known. */
uint32_t struck_terminal_size(void)
{
  struct winsize size;
  if (terminal < 0 || ioctl(terminal, TIOCGWINSZ, &size) != 0)
    return 0;
  return (uint32_t)size.ws_col << 16 | size.ws_row;
}

int32_t struck_terminal_write(const char *text, size_t length)
{
  return terminal < 0 ? -EBADF : write_all(text, length);
}

/* Stops the process as Ctrl+Z does, with its whole job, the terminal given
 * back while it is stopped. */
int32_t struck_terminal_suspend(void)
{
  if (terminal < 0)
    return -EBADF;
  leave();
  if (kill(0, SIGTSTP) != 0)
  {
    int32_t failed = -errno;
    enter();
    return failed;
  }
  /* SIGCONT's handler has entered again, unless nothing stopped. */
  return entered ? 0 : enter();
}
