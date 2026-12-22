# keys

A program that reads the terminal with the package [`terminal`](../../packages/terminal/README.md). It prints each key, click, paste, resize and focus change on a line of its own, until `q` or Ctrl+C.

```sh
$ struck run start
Press keys, click, paste or resize; q ends.
a
ctrl+right
press primary 3,4
paste "two⏎lines"
resize 90x30
q
```

The manifest names the package by `path`, so the example builds from this repository with no network.
