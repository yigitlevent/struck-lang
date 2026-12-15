# cli

The command line of a Struck program: its flags and positional arguments, and help text colored with [`color`](../color/README.md).

```sh
struck package add https://github.com/yigitlevent/struck-lang/tree/main/packages/cli
```

```struck-sketch
import cli(Args);
import cli:args(help);

let main() {
  let args = Args.read();
  if (args.has("--help")) {
    let text = help("tool", "tool [--help] FILE");
    print("{text}");
  }
}
```

| Item | What it does |
| --- | --- |
| `Args.read()` | The command line the program was run with |
| `Args.parse(words)` | `words` as a command line, the program's name first |
| `args.flags` | The words that start with `-`, in order |
| `args.positional` | The other words, in order |
| `args.has(flag)` | Whether the flag was given, written with its dashes |
| `help(name, usage)` | `name` colored, then `usage` |

`cli` depends on `color`. A project that uses `color` itself adds it to its own `dependencies`: a dependency's dependency is not in scope.

Releases are tagged `cli-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
