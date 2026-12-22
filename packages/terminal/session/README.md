# terminal_session

Tests of `terminal`'s `Session` on a real terminal: `c/player.c` opens a pseudo-terminal and plays the user, who types, resizes the window and sends signals. They run only natively, since a session is all system calls:

```sh
struck test --native
```
