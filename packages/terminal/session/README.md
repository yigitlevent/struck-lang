# terminal_session

Tests of `terminal`'s `Session` on a real terminal: `c/player.c` opens a pseudo-terminal and plays the user, who types, resizes the window and sends signals. Run them natively, as programs run, since a session is all system calls:

```sh
struck test --native
```
