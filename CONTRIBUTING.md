# Contributing to Wavy-Flo

Thank you for helping. Bug reports, ideas and code are all welcome.

- **Bugs:** open an [issue](https://github.com/Kibo4aa/Wavy-Flo-Releases/issues) saying
  what you did, what you expected and what happened, with your version of Wavy-Flo, your
  system, processor and graphics card. If Wavy-Flo crashed, attach the `crash-report*.txt`
  and `wavy-flo-log.txt`: on Windows they are beside the program, in
  `%LOCALAPPDATA%\Programs\Wavy-Flo RS`; on a Mac in your home folder, in
  `Library/Application Support/Wavy-Flo`. A small project file that shows the problem helps
  most.
- **Code:** open a pull request with one change at a time.
  - Build it and run the tests first ([README](README.md#building-it)). Every one of them
    should pass.
  - Real-time playback on modest hardware is the first goal, with and without a graphics
    card, and never by drawing less well. Measure a change that touches rendering, and say
    what you measured (`Wavy-Flo-RS --render-benchmark <project>`;
    `tools/make_everyday_projects.py` and `tools/make_heavy_projects.py` write projects to
    measure with).
  - A change that is not meant to alter the picture leaves it the same to the bit.
  - Nothing new that ties Wavy-Flo to one system: the same code runs on Windows and on a
    Mac.
  - Follow the code around your change: its naming, its comments, its layout.
- **Licence:** by sending a contribution you agree that it is licensed under the GNU
  General Public License, version 3 or later, like the rest of Wavy-Flo. Send only work
  that is yours to give, or that carries a licence compatible with it.
- **Effects:** an effect of your own can live in your own repository.
  [PLUGINS.md](resources/shipped/PLUGINS.md) says how one is written. The SDK for C and C++
  is under the MIT License, so that an effect written with it can be under any licence you
  like: it is in the branch `cpp`, in
  [source/sdk](https://github.com/Kibo4aa/Wavy-Flo-Releases/tree/cpp/source/sdk).

## How the source comes here

The day's work is done in a private repository. With each release its source is put here
as one commit, so what you read is always the source of a version you can download. A pull
request merged here stays in the history under your name, and is brought into the private
repository before the next release, so that nothing of it is lost.

## Credit

Everyone who helps is credited.

- **Code:** the commits in your pull request keep your name. GitHub lists you among the
  [contributors](https://github.com/Kibo4aa/Wavy-Flo-Releases/graphs/contributors), as long
  as your commits use an email address linked to your GitHub account. When several people
  made one change, add a line to the commit message for each of the others:
  `Co-authored-by: Name <email>`.
- **Everything else:** bug reports, testing, translations, demos, tutorials, art and
  effect packs. Your name goes in [CREDITS.md](CREDITS.md), under the heading that fits.
  Add it in your pull request, or ask in your issue and it will be added for you.
- **In Wavy-Flo:** CREDITS.md is built into the program and shown in
  **Help > About Wavy-Flo**.
