# Security Policy

This page says which versions get security fixes, what counts as a vulnerability, and how to report one in private.

## Supported versions

Struck is below 1.0. Only the latest release of each component gets security fixes:

| Component | Supported |
| --- | --- |
| The compiler (`struck`) | The latest release |
| The VS Code extension | The latest release |

## What counts as a vulnerability

Report these in private:

- The compiler, the language server (`struck --lsp`) or the SAI server (`struck --stdio`) runs code, or reads or writes files outside the project, when it only checks, formats or opens source it was given.
- The C runtime (`compiler/assets/runtime/struck_rt.c`) or the standard library corrupts memory in a program that the compiler accepted and that has no `unsafe` code.
- The install scripts or the VS Code extension run or fetch something they should not.
- A release artifact differs from what its tagged source builds.

These are ordinary bugs. Open a public issue for them:

- The compiler accepts a program that breaks an ownership rule, or rejects a correct one.
- The compiler crashes, hangs or overflows its stack on some input.
- A wrong or missing diagnostic.

If you are not sure which kind you have, report it in private.

## How to report

Use GitHub's private reporting: open the repository's **Security** tab and choose **Report a vulnerability**, or go to [the new advisory form](https://github.com/yigitlevent/struck-lang/security/advisories/new). Do not open a public issue, and do not describe the problem in a pull request.

Include:

- The component and its version (`struck --version`).
- Your operating system, and the `clang` version if the problem is in a built program.
- The smallest source or input that shows the problem, and the command you ran.
- What happens, and what an attacker could do with it.

## What happens next

1. The maintainer confirms that the report arrived, within 7 days.
2. The maintainer says whether it is accepted as a vulnerability, and asks for more detail if it is needed.
3. A fix is written in private and released. The report stays private until then.
4. The advisory is published with the fix, and it credits you unless you ask not to be named.
