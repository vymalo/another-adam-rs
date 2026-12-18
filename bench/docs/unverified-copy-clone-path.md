# The bench: unverified, the copy clone path

Part of [tests and what is unverified](tests-and-what-is-unverified.md).

* **The copy clone path (the `agentPath` attribute) and the egress probe on real images.** *Verified 2026-11-19* in NodeBB `04998908`: `run_script.sh` copies `install/package.json`, runs `npm install` and `npx mocha`, and NodeBB's `.gitignore` ignores `node_modules/`, `config.json`, `/package.json` and `package-lock.json`. With npm 10.9.9, `npm install` in a directory whose `node_modules` is a link removes the link and installs afresh. *Unverified:*
  * that the copy makes the two NodeBB tasks (`04998908`, `05f22361`) keep on the owner's host;
  * which module made the six `test/user/emails.js` tests fail through the links;
  * the time a copy adds per image;
  * the probe in every task image (it needs `bash` with `/dev/tcp`; a missing one is `infra`, never a fail).
