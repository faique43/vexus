# vexus plugin for Claude Code

Tells Claude Code where to look in your repo before it starts grepping. On each
prompt, a hook searches a local index and adds a few likely code locations,
about 100 tokens.

```text
/plugin marketplace add faique43/vexus
/plugin install vexus@vexus
```

Then, once in each repo you want it in:

```text
/vexus:setup
```

That installs the `vexus` program if you don't have it and indexes the repo in
the background. The hook does nothing in repos without an index.

- **What runs:** `scripts/prompt-hook.sh` on each prompt. It finds the `vexus`
  program on your `PATH` or where its installer puts it, and runs
  `vexus hook prompt` on your machine. That can also refresh the index in the
  background. Your code and prompts aren't sent anywhere by vexus.
- **What it reads:** the prompt and the repo's index. It also checks your Claude
  Code settings files for a hook from `vexus init`, so it never adds hints twice.
- **What's downloaded:** the program, from this project's GitHub releases, and a
  search model of about 160 MB from Hugging Face, once.
- **To remove it:** `/plugin uninstall vexus@vexus`, then delete `.vexus/` in
  each repo and the program from `~/.local/bin`.

Repos already set up with `vexus init` keep their own hook, and the plugin stays
out of the way there. Results and limits are in the
[main README](https://github.com/faique43/vexus#benchmarks).
