# Connect to a game in the Functor sandbox

Your user has a game open at functor.games and gave you a code like `47583-cb3n5ebut357hp072vvv`.
With the `functor` command on this computer you can read and change that game while it runs.

1. Check the command: `functor --version`. It must be 0.2.0 or newer. If it is missing or older,
   ask your user before you install it:
   - macOS and Linux: `curl -fsSL https://raw.githubusercontent.com/tommy-xr/functor/main/install.sh | sh`
   - Windows: `irm https://raw.githubusercontent.com/tommy-xr/functor/main/install.ps1 | iex`
   The installer prints where it put the program. That may not be on your PATH, or come after an
   older one, so use that full path as `functor` below, and check its version.
2. Start `functor connect <code>` **in the background**. It runs until you stop it.
3. Read what it prints and follow it: it has the address to use and everything you can do there.

The browser asks your user to let functor.games reach apps on this device. Tell them to choose Allow.
Stop the command when your user is done.
