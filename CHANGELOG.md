# Changelog

## [0.47.0](https://github.com/vymalo/another-adam-rs/compare/v0.46.0...v0.47.0) (2026-12-26)


### ⚠ BREAKING CHANGES

* **agent-fs:** `AgentFrontmatter`, `AgentInfo`, `RecordedRequest` and `RequestShape` gain a public field.
* **person:** Claims and VerifiedPerson have the field memory.
* **a2a:** ExtensionConfig::memory takes the agent's name.
* **memory:** `RunSubject::project` takes what the run may do with the memory; `RunScope`, `PassOver::EachHolder`, `Claims` and `VerifiedPerson` have new members.

### Features

* **a2a:** say on the card which memory is the agent's own ([#1114](https://github.com/vymalo/another-adam-rs/issues/1114)) ([371b022](https://github.com/vymalo/another-adam-rs/commit/371b022179e8583b3dcc72dd114d3387c07dbe8e))
* **a2a:** say which limit of a shared project stopped a run ([#1117](https://github.com/vymalo/another-adam-rs/issues/1117)) ([d693b71](https://github.com/vymalo/another-adam-rs/commit/d693b71ce323f7fcd022f61c32603e8b90a80ee8))
* **agent-fs:** let a folder name today's date to its model ([#1119](https://github.com/vymalo/another-adam-rs/issues/1119)) ([fe7244c](https://github.com/vymalo/another-adam-rs/commit/fe7244c341f4d486f482153a08bb1968c56789d4))
* **memory:** an agent may keep its own memory in its database ([#1116](https://github.com/vymalo/another-adam-rs/issues/1116)) ([4a0bfa6](https://github.com/vymalo/another-adam-rs/commit/4a0bfa6b9560eb42a34d2c659aa642f5db0011a0))
* **memory:** keep a project's memory apart ([#1112](https://github.com/vymalo/another-adam-rs/issues/1112)) ([c5f9275](https://github.com/vymalo/another-adam-rs/commit/c5f927567bca2745ffd30c9b21e7c023f8ecda73))
* **person:** a message says what a run may do with the memory of the person ([#1115](https://github.com/vymalo/another-adam-rs/issues/1115)) ([602dae8](https://github.com/vymalo/another-adam-rs/commit/602dae87ec0b9f1ff01da103d81359fa2e28bf3c))


### Bug Fixes

* **assembly:** the loader of attached tools says that it is no web search ([#1118](https://github.com/vymalo/another-adam-rs/issues/1118)) ([b440a55](https://github.com/vymalo/another-adam-rs/commit/b440a55efa942a056d2956701c7fc89a7d291220))


### Documentation

* **llm-agent:** link the time tool from current_date_turn ([#1120](https://github.com/vymalo/another-adam-rs/issues/1120)) ([b634be7](https://github.com/vymalo/another-adam-rs/commit/b634be7e408bcb22fa3fd602caad0fc39f70e553))


### Chores

* **deploy:** bump coder to sha-602dae8 ([6b85516](https://github.com/vymalo/another-adam-rs/commit/6b855168a9071b92306adb7eddc5c06b1cd16246))
* **deploy:** bump coder to sha-63e9862 ([4750514](https://github.com/vymalo/another-adam-rs/commit/47505144576bd1e34d58771d149dd5512199487e))
* **deploy:** bump coder to sha-9c9a16d ([4809ab6](https://github.com/vymalo/another-adam-rs/commit/4809ab66446636fb4f50454f336486e9e5a8136e))
* **deploy:** bump coder to sha-c5f9275 ([1e15ed2](https://github.com/vymalo/another-adam-rs/commit/1e15ed2acb72e84c79a6bd083d2288475eba0b81))
* **deploy:** bump coder to sha-d693b71 ([d0cdce7](https://github.com/vymalo/another-adam-rs/commit/d0cdce71b94fbc344463542ea2cd5ee1558a7d59))

## [0.46.0](https://github.com/vymalo/another-adam-rs/compare/v0.45.0...v0.46.0) (2026-12-26)


### Features

* draw a `show` call while the model still writes it ([#1097](https://github.com/vymalo/another-adam-rs/issues/1097)) ([e8c3aca](https://github.com/vymalo/another-adam-rs/commit/e8c3aca31a55d7534a9d32d69b0449c9e48e75c5))
* **memory:** a catalog of what a person sees and may delete ([#1100](https://github.com/vymalo/another-adam-rs/issues/1100)) ([86157ae](https://github.com/vymalo/another-adam-rs/commit/86157ae2246ff40ad24f1bc26e6c20fe00f59925))
* **memory:** a person lists and forgets what an agent learned with them (memory/v1) ([#1109](https://github.com/vymalo/another-adam-rs/issues/1109)) ([77a053c](https://github.com/vymalo/another-adam-rs/commit/77a053cce537a46baa94f4562c5410ef50a527e2))
* **memory:** a scope that names whose memory it is ([#1101](https://github.com/vymalo/another-adam-rs/issues/1101)) ([30d5b87](https://github.com/vymalo/another-adam-rs/commit/30d5b875447d0830cb3cfc8efae0ed9d619e1cb4))
* **memory:** copies of L1 converge, and a forget reaches all of them ([#1106](https://github.com/vymalo/another-adam-rs/issues/1106)) ([2988de4](https://github.com/vymalo/another-adam-rs/commit/2988de4f7097a1528bb78da78b0f66c809e39ed8))
* **memory:** each verified person has their own memory ([#1102](https://github.com/vymalo/another-adam-rs/issues/1102)) ([ba96a93](https://github.com/vymalo/another-adam-rs/commit/ba96a937348a0219afb24976e7ad7eaba977cb35))
* **memory:** list and forget over the real stores, with the chats a lesson came from ([#1108](https://github.com/vymalo/another-adam-rs/issues/1108)) ([0e3e338](https://github.com/vymalo/another-adam-rs/commit/0e3e338fcd543c321acf882758f4137692889e72))
* **memory:** places, forget all and devices in memory/v1 ([#1107](https://github.com/vymalo/another-adam-rs/issues/1107)) ([e63191e](https://github.com/vymalo/another-adam-rs/commit/e63191eaa1dfa9c43cb5685ab4c7adbdf205ac69))
* **memory:** several chats are separate proof inside one person's memory ([#1104](https://github.com/vymalo/another-adam-rs/issues/1104)) ([84bb573](https://github.com/vymalo/another-adam-rs/commit/84bb573c4e4b9ac19adcfabc27bac7a6dbc3eb7c))
* **model:** carry a project owner's pledge from the message to the model gateway ([#1111](https://github.com/vymalo/another-adam-rs/issues/1111)) ([9c9a16d](https://github.com/vymalo/another-adam-rs/commit/9c9a16da2bf31ae33615b042d4c9feadab955aa2))


### Bug Fixes

* **ui:** send a drawn block as it ended once the next one begins ([#1099](https://github.com/vymalo/another-adam-rs/issues/1099)) ([3cd819c](https://github.com/vymalo/another-adam-rs/commit/3cd819c212a8d13404f9fe3dbe1f2f9343770f50))


### Documentation

* **memory:** say that a memory's device is an id ([#1105](https://github.com/vymalo/another-adam-rs/issues/1105)) ([1a83dbf](https://github.com/vymalo/another-adam-rs/commit/1a83dbf203f02e42427bb44ebe8c0e204b694157))


### Tests

* **adam-ui:** build the nesting test only with thread-tools ([#1110](https://github.com/vymalo/another-adam-rs/issues/1110)) ([f75046e](https://github.com/vymalo/another-adam-rs/commit/f75046e68d2472e529a04b55ca19f628fffb61de))
* update the snapshots of the show tool ([#1103](https://github.com/vymalo/another-adam-rs/issues/1103)) ([6790ec3](https://github.com/vymalo/another-adam-rs/commit/6790ec317947b4565860be40fed25e3d1aef907e))


### Chores

* **deploy:** bump coder to sha-1a83dbf ([114e1af](https://github.com/vymalo/another-adam-rs/commit/114e1afcf9c582930cd33b8a148df4d02b30f967))
* **deploy:** bump coder to sha-5adb85c ([51f7471](https://github.com/vymalo/another-adam-rs/commit/51f747119f278d480bd71e8e1dd6f87673e4de5e))
* **deploy:** bump coder to sha-987327e ([a397fc2](https://github.com/vymalo/another-adam-rs/commit/a397fc20b8e7c209ea5ecf11aa0ac6dfed432270))
* **deploy:** bump coder to sha-e8c3aca ([421434c](https://github.com/vymalo/another-adam-rs/commit/421434c2245a2225a33d03c2c62ff2caf387a057))
* **deploy:** bump coder to sha-ea19e84 ([d0b5836](https://github.com/vymalo/another-adam-rs/commit/d0b58369a297007e580dfd7ef976e1f5225d0e55))
* **deploy:** bump coder to sha-f75046e ([11a5c55](https://github.com/vymalo/another-adam-rs/commit/11a5c5584ddab763e217ee9169d7a3b9331c347a))

## [0.45.0](https://github.com/vymalo/another-adam-rs/compare/v0.44.0...v0.45.0) (2026-12-25)


### Features

* **adam-ui:** let show hold blocks inside tabs, folds and stacks ([#1094](https://github.com/vymalo/another-adam-rs/issues/1094)) ([1574ca3](https://github.com/vymalo/another-adam-rs/commit/1574ca33a43ea687a1154b4802f017ec30ed1239))
* **llm-agent:** a helper its parent waits for can ask the person ([#1096](https://github.com/vymalo/another-adam-rs/issues/1096)) ([987327e](https://github.com/vymalo/another-adam-rs/commit/987327eae53248b5e0e0b5a48fab0f5f27b329ec))
* **questions:** code in a question's option ([#1095](https://github.com/vymalo/another-adam-rs/issues/1095)) ([5adb85c](https://github.com/vymalo/another-adam-rs/commit/5adb85c18c0b92df6e173ed8d76353a617919edc))
* **steps:** name an answer's sources and the files a run changed ([#1093](https://github.com/vymalo/another-adam-rs/issues/1093)) ([d668b0e](https://github.com/vymalo/another-adam-rs/commit/d668b0ea954875d0dd275e230e398efa42f1a99b))


### Bug Fixes

* **a2a:** take a person's session options and answer a delete ([#1092](https://github.com/vymalo/another-adam-rs/issues/1092)) ([b4eabac](https://github.com/vymalo/another-adam-rs/commit/b4eabac3ed6001d025b24c0e64efbfc237c37087))


### Documentation

* **roadmap:** the list of tools that wait for a person's yes is built ([#1090](https://github.com/vymalo/another-adam-rs/issues/1090)) ([4085f4c](https://github.com/vymalo/another-adam-rs/commit/4085f4cde3448bb371206fabbe15c99c7b1a33ec))


### Chores

* **deploy:** bump coder to sha-8878214 ([90ee8aa](https://github.com/vymalo/another-adam-rs/commit/90ee8aa77be44098ba4f033130b367ba92055d79))
* **deploy:** bump coder to sha-b4eabac ([e51ad3f](https://github.com/vymalo/another-adam-rs/commit/e51ad3f20a543ceb94b32777a0858bf192e42f42))

## [0.44.0](https://github.com/vymalo/another-adam-rs/compare/v0.43.2...v0.44.0) (2026-12-25)


### ⚠ BREAKING CHANGES

* **agent:** `adam_runtime::Transition` gains `Wait`, and `adam_llm_agent::Approval` gains `expires_at`. Update every worker before an agent waits with a limit: an older one drops it.
* **store:** StoreActivity::open_runs is gone, and /internal/activity no longer holds openRuns. GET /internal/activity/revision still does.
* **agent-fs:** a subagent called `compaction` is no longer offered to its parent. `AgentManifest` and `EmbeddedAgent` gain the public field `compaction`, and `AgentInfo` gains `compaction_prompt`.

### Features

* **a2a:** a call that waits for the person is data, answered by its id (approvals/v1) ([#1081](https://github.com/vymalo/another-adam-rs/issues/1081)) ([4cbb457](https://github.com/vymalo/another-adam-rs/commit/4cbb457006654deeeda52fdd63a5776f540c4d5a))
* **a2a:** say as a code that the CPU guard stopped a run ([#1080](https://github.com/vymalo/another-adam-rs/issues/1080)) ([b0f3719](https://github.com/vymalo/another-adam-rs/commit/b0f37198038bc22df2d8f0d5dd501d0804dddc90))
* **agent-fs:** let a folder say how its history is summarised ([#1082](https://github.com/vymalo/another-adam-rs/issues/1082)) ([135b8b8](https://github.com/vymalo/another-adam-rs/commit/135b8b8d0e81d81dfeff09547e828d558af85fd3))
* **agent:** APPROVAL_TOOLS names the tools that wait for the person's yes ([#1087](https://github.com/vymalo/another-adam-rs/issues/1087)) ([6339360](https://github.com/vymalo/another-adam-rs/commit/63393608729494e00b8c4c8737a3f0f781670fb7))
* **agent:** refuse a held call after 24 hours, and let the run go on ([#1088](https://github.com/vymalo/another-adam-rs/issues/1088)) ([43fe210](https://github.com/vymalo/another-adam-rs/commit/43fe21000c515a35bcf29cccb180beb9708c0074))
* **confine:** limit and sandbox commands on macOS ([#1077](https://github.com/vymalo/another-adam-rs/issues/1077)) ([24d6ea1](https://github.com/vymalo/another-adam-rs/commit/24d6ea1fcbd6a2c3a724772731e21e6d9faafe03))


### Bug Fixes

* **model:** the gateway's own-key sentence is read on the signed path ([#1085](https://github.com/vymalo/another-adam-rs/issues/1085)) ([0364366](https://github.com/vymalo/another-adam-rs/commit/03643661c8790409f232f4c30092383c7fa6f28b))


### Performance

* **store:** answer the sleep poll without the epoch counts ([#1078](https://github.com/vymalo/another-adam-rs/issues/1078)) ([e037f98](https://github.com/vymalo/another-adam-rs/commit/e037f982987769c28edd0914ebec7de0a255408b)), closes [#1076](https://github.com/vymalo/another-adam-rs/issues/1076)


### Refactoring

* **xtask:** move the chart, image and cluster scripts to cargo xtask ([#1083](https://github.com/vymalo/another-adam-rs/issues/1083)) ([589ed95](https://github.com/vymalo/another-adam-rs/commit/589ed95d66c6d264fbf54986b8a444669104fc15))
* **xtask:** move the dev and bench scripts to cargo xtask ([#1089](https://github.com/vymalo/another-adam-rs/issues/1089)) ([4025302](https://github.com/vymalo/another-adam-rs/commit/4025302e5ca99e3ebbda9f1cfd035d31c3008eb4))


### Documentation

* **roadmap:** bring the roadmap up to date with main on 2026-12-24 ([#1079](https://github.com/vymalo/another-adam-rs/issues/1079)) ([0cf5e84](https://github.com/vymalo/another-adam-rs/commit/0cf5e84115422467a051dcd18e0b669f4381c169))


### Tests

* **store:** add a load test that names what limits the PostgreSQL store ([#1084](https://github.com/vymalo/another-adam-rs/issues/1084)) ([9657b32](https://github.com/vymalo/another-adam-rs/commit/9657b32744687e13588dba32dd271e0409cae853))


### Chores

* **deploy:** bump coder to sha-135b8b8 ([8b89497](https://github.com/vymalo/another-adam-rs/commit/8b8949712d182a0a9628c0fd6dc53257e65251af))
* **deploy:** bump coder to sha-139455d ([e0a0a2c](https://github.com/vymalo/another-adam-rs/commit/e0a0a2cd5f276158eab3ffaf162106abeb07f686))
* **deploy:** bump coder to sha-589ed95 ([c6a6bb6](https://github.com/vymalo/another-adam-rs/commit/c6a6bb6d0cfd23e0558fc264d12f56705220d61a))
* **deploy:** bump coder to sha-b0f3719 ([6abca4d](https://github.com/vymalo/another-adam-rs/commit/6abca4da0d5e2c2ea5a43d43c9069138253e9b98))
* **deploy:** bump coder to sha-e037f98 ([c7cd872](https://github.com/vymalo/another-adam-rs/commit/c7cd872c18c94ab787d173608a080ae7239a6877))

## [0.43.2](https://github.com/vymalo/another-adam-rs/compare/v0.43.1...v0.43.2) (2026-12-23)


### Bug Fixes

* **service:** accept a lease answer that holds a renewal handle ([#1074](https://github.com/vymalo/another-adam-rs/issues/1074)) ([0b28c60](https://github.com/vymalo/another-adam-rs/commit/0b28c60cd3b10cbfab72e042f0f795f0c1210fa0))


### Tests

* **env-kubernetes:** run the pod tests on a paused clock ([#1073](https://github.com/vymalo/another-adam-rs/issues/1073)) ([bd95c53](https://github.com/vymalo/another-adam-rs/commit/bd95c53accc5d810b890173bfdc391ecbc0db98c))


### Chores

* **deploy:** bump coder to sha-b721aaf ([fde3148](https://github.com/vymalo/another-adam-rs/commit/fde3148133c63e217284785f585a39681a85f130))

## [0.43.1](https://github.com/vymalo/another-adam-rs/compare/v0.43.0...v0.43.1) (2026-12-23)


### Bug Fixes

* **confine:** keep the mode of folders the sandbox did not make ([#1071](https://github.com/vymalo/another-adam-rs/issues/1071)) ([37115df](https://github.com/vymalo/another-adam-rs/commit/37115df1e7af7427b9919c87a0015f3ffeb5d996))


### Tests

* **a2a-runtime,person:** ask for the features each crate's own tests need ([#1069](https://github.com/vymalo/another-adam-rs/issues/1069)) ([395398d](https://github.com/vymalo/another-adam-rs/commit/395398d34d9efdd9f437f8c36332bb3e9e9bf20e))

## [0.43.0](https://github.com/vymalo/another-adam-rs/compare/v0.42.0...v0.43.0) (2026-12-23)


### Features

* **a2a:** declare the sandbox and its limits on the usage/v1 card entry ([#1063](https://github.com/vymalo/another-adam-rs/issues/1063)) ([3b8bec0](https://github.com/vymalo/another-adam-rs/commit/3b8bec034bcae3a6e0aecc7157f0d0b56682c2bd))


### Bug Fixes

* **a2a-runtime:** count the helpers a stopped or failed run had not counted ([#1067](https://github.com/vymalo/another-adam-rs/issues/1067)) ([bb482b8](https://github.com/vymalo/another-adam-rs/commit/bb482b8a1a937a6df1d931b1d57813800d60f6bd))
* **images:** move the workspace image to 1.100.0-6fde59f, without domutils ([#1066](https://github.com/vymalo/another-adam-rs/issues/1066)) ([3cab219](https://github.com/vymalo/another-adam-rs/commit/3cab219d2d3589fd61f7b8a13aaeae35292bb888))
* **runtime:** log a run that ends failed or cancelled ([#1061](https://github.com/vymalo/another-adam-rs/issues/1061)) ([f3497f3](https://github.com/vymalo/another-adam-rs/commit/f3497f36996196eb4af3115ec8158023536b1453))


### Performance

* **store-postgres:** read activity in one pass over the open runs ([#1065](https://github.com/vymalo/another-adam-rs/issues/1065)) ([7841baa](https://github.com/vymalo/another-adam-rs/commit/7841baab070766047c0ec9f5f5bbd9e4bf07ba7a)), closes [#1056](https://github.com/vymalo/another-adam-rs/issues/1056)


### Tests

* **process-job:** wait for the job's time limit to end the spinner ([#1062](https://github.com/vymalo/another-adam-rs/issues/1062)) ([3b910bd](https://github.com/vymalo/another-adam-rs/commit/3b910bd56419f09ed0a1165675f33d70d32bd682))


### Chores

* **deploy:** bump coder to sha-3cab219 ([9557ccf](https://github.com/vymalo/another-adam-rs/commit/9557ccf6ba2316603976909016d460b3f4bff1f1))
* **deploy:** bump coder to sha-a6fa35d ([4b1e77f](https://github.com/vymalo/another-adam-rs/commit/4b1e77f5696d75cc995bce5d57892dde411d0535))

## [0.42.0](https://github.com/vymalo/another-adam-rs/compare/v0.41.0...v0.42.0) (2026-12-22)


### Features

* **model-pick:** accept the name of a person's own model ([#1060](https://github.com/vymalo/another-adam-rs/issues/1060)) ([2ba5beb](https://github.com/vymalo/another-adam-rs/commit/2ba5bebe17570ac030adff540bf4a1288f29c073))


### Bug Fixes

* **llm-agent:** log a refused repeat and a run that fails at a limit ([#1059](https://github.com/vymalo/another-adam-rs/issues/1059)) ([386653c](https://github.com/vymalo/another-adam-rs/commit/386653c2e4c123d5ff7fffadca914296623c0de9))
* **release:** wait for the registry when a pushed chart cannot be tagged yet ([#1058](https://github.com/vymalo/another-adam-rs/issues/1058)) ([ebad07f](https://github.com/vymalo/another-adam-rs/commit/ebad07f3c7fc974c6dbebb39ae1124d4c49c9648))


### Documentation

* **windows:** say why the workspace refuses every symbolic link ([#1054](https://github.com/vymalo/another-adam-rs/issues/1054)) ([d12359a](https://github.com/vymalo/another-adam-rs/commit/d12359af6a9e5566a4ca58613e8a92933f99d92f))


### Chores

* **deploy:** bump coder to sha-aa03090 ([354c33b](https://github.com/vymalo/another-adam-rs/commit/354c33b350d2f4f6b96a3f28ed59130c7d33a00d))
* **deploy:** bump coder to sha-d12359a ([91c548d](https://github.com/vymalo/another-adam-rs/commit/91c548d95079b9289e28a11bd5917ab94b87ea4d))
* **deploy:** bump coder to sha-ebad07f ([7c9a2da](https://github.com/vymalo/another-adam-rs/commit/7c9a2daab6b570361a09f31bde0a873f53a86438))

## [0.41.0](https://github.com/vymalo/another-adam-rs/compare/v0.40.0...v0.41.0) (2026-12-20)


### Features

* **a2a:** feed the process's real pools to resources/v1 in adam-agent and the coder (ADR 0117) ([#1053](https://github.com/vymalo/another-adam-rs/issues/1053)) ([7448d6f](https://github.com/vymalo/another-adam-rs/commit/7448d6f7b0bccd16971c1212b40a74f356bd78f1))
* **a2a:** report the process's pools as resources/v1 (ADR 0117, gap 27) ([#1050](https://github.com/vymalo/another-adam-rs/issues/1050)) ([fd4d134](https://github.com/vymalo/another-adam-rs/commit/fd4d134b13224f97169f3491e231322f44ea6c34))
* **coder:** keep the explorer open and helpers across messages (ADR 0045 slice 8) ([#1040](https://github.com/vymalo/another-adam-rs/issues/1040)) ([30a2967](https://github.com/vymalo/another-adam-rs/commit/30a29670100f05827ccad57bd3c044ebecaa2d74))
* **confine:** hold a Windows command to its limits with a Job Object ([#1051](https://github.com/vymalo/another-adam-rs/issues/1051)) ([f937368](https://github.com/vymalo/another-adam-rs/commit/f937368ef4883b316e1cef29e5d1acd7e058fb30))
* **engine:** Say::with_mode picks the mode of a message's run (gap 33) ([#1046](https://github.com/vymalo/another-adam-rs/issues/1046)) ([58f2db1](https://github.com/vymalo/another-adam-rs/commit/58f2db1e6a0caa73d88f4cdb386efdbc2d552470))


### Bug Fixes

* **env-kubernetes:** the idle sweep spares a pod the CPU guard sees burning CPU ([#1049](https://github.com/vymalo/another-adam-rs/issues/1049)) ([556b4b4](https://github.com/vymalo/another-adam-rs/commit/556b4b47217ac2aa66e699e41579fa56fb7c9a2c))
* **lsp:** treat rust-analyzer as reporting its status before its first one ([#1047](https://github.com/vymalo/another-adam-rs/issues/1047)) ([e9a8e32](https://github.com/vymalo/another-adam-rs/commit/e9a8e32467078407600e34a29ebc28a314bd4bf5))
* **process-job:** import IsProcessInJob only in the tests that use it ([#1039](https://github.com/vymalo/another-adam-rs/issues/1039)) ([42a3f10](https://github.com/vymalo/another-adam-rs/commit/42a3f108c5dd66cda8953ad0869c02caabe5fb39))


### Tests

* **code-tools:** the unit tests of adam-code-tools run on Windows (ADR 0114 slice 11) ([#1035](https://github.com/vymalo/another-adam-rs/issues/1035)) ([322bc41](https://github.com/vymalo/another-adam-rs/commit/322bc4175c594159f7b22123645076c593455fa2))
* **engine:** run the engine's resume tests on Windows (ADR 0114 slice 12) ([#1048](https://github.com/vymalo/another-adam-rs/issues/1048)) ([f53246c](https://github.com/vymalo/another-adam-rs/commit/f53246cbcf51eb2e4c2f7fd46a8136f06a40b460))
* **scenarios:** add adam-scenarios, one nextest test per Gherkin scenario ([#1041](https://github.com/vymalo/another-adam-rs/issues/1041)) ([bce4c2b](https://github.com/vymalo/another-adam-rs/commit/bce4c2b484e08c87804846d2038bb8562ba0fd5f))
* **scenarios:** add the uploads/v1 scenarios for the agent's client ([#1045](https://github.com/vymalo/another-adam-rs/issues/1045)) ([8d59ff1](https://github.com/vymalo/another-adam-rs/commit/8d59ff17198fff5aa83a406de09723c66ea8e777))
* **scenarios:** state what a Say mode means as pending scenarios (gap 33) ([#1044](https://github.com/vymalo/another-adam-rs/issues/1044)) ([ef58a41](https://github.com/vymalo/another-adam-rs/commit/ef58a412f72b4477905c9b8f6a2e08b8c60dfeb1))


### Continuous Integration

* **release:** say re-run needed when coder.yml was cancelled; time-box the macOS Homebrew jobs ([#1038](https://github.com/vymalo/another-adam-rs/issues/1038)) ([6d9cf2e](https://github.com/vymalo/another-adam-rs/commit/6d9cf2ee044d4fb7b5efb8f8b23a0172c5580fca))


### Chores

* **deploy:** bump coder to sha-01f72a4 ([c52aa95](https://github.com/vymalo/another-adam-rs/commit/c52aa954974cfb7a52726993faa08adbb54b5474))
* **deploy:** bump coder to sha-30a2967 ([4017426](https://github.com/vymalo/another-adam-rs/commit/4017426a332be786bfbab6831009168ac4fb3f5a))
* **deploy:** bump coder to sha-556b4b4 ([03afa97](https://github.com/vymalo/another-adam-rs/commit/03afa97c85e212078ee3eb067bcbfff4f345adcc))
* **deploy:** bump coder to sha-58f2db1 ([df1df92](https://github.com/vymalo/another-adam-rs/commit/df1df9226845256e0d310b3b27ec21c0c0e92494))
* **deploy:** bump coder to sha-6d9cf2e ([fb63bbe](https://github.com/vymalo/another-adam-rs/commit/fb63bbeb2efb46dd67c81c95bd352086d5dcc55f))
* **deploy:** bump coder to sha-8d59ff1 ([1283548](https://github.com/vymalo/another-adam-rs/commit/12835487c90d837e8288e2ef04a9c0df53f7b962))
* **deploy:** bump coder to sha-ef58a41 ([d197cdd](https://github.com/vymalo/another-adam-rs/commit/d197cdd48cbbf4af34b05c00524b887ac70836e0))
* **deploy:** bump coder to sha-f53246c ([2bfd602](https://github.com/vymalo/another-adam-rs/commit/2bfd6021e6dc9cde24a5e95111b60add75898472))
* **deploy:** bump coder to sha-fd4d134 ([fcb1985](https://github.com/vymalo/another-adam-rs/commit/fcb1985c6e9cd57f5f20feab4dc51858bd589015))

## [0.40.0](https://github.com/vymalo/another-adam-rs/compare/v0.39.4...v0.40.0) (2026-12-19)


### Features

* **code-tools:** a command runs in a Job Object on Windows (ADR 0114 slice 9) ([#1032](https://github.com/vymalo/another-adam-rs/issues/1032)) ([835db99](https://github.com/vymalo/another-adam-rs/commit/835db99edda0614f590f3e7c338722f116cb05f3))
* **coder:** the reviewer is a kept-open session the coder sends a second round (ADR 0045) ([#1016](https://github.com/vymalo/another-adam-rs/issues/1016)) ([f91e7c5](https://github.com/vymalo/another-adam-rs/commit/f91e7c55d58ead4332449bea7ae60cc7dfafd28f))
* **engine:** adam-engine builds on Windows; a command is refused there (ADR 0114 slice 8) ([#1030](https://github.com/vymalo/another-adam-rs/issues/1030)) ([3416dab](https://github.com/vymalo/another-adam-rs/commit/3416dabbf55be29d4df919139e2baff1bee75570))
* **store-sqlite:** adam-store-sqlite builds on Windows, locked with LockFileEx (ADR 0114 slice 10) ([#1033](https://github.com/vymalo/another-adam-rs/issues/1033)) ([e95dd2e](https://github.com/vymalo/another-adam-rs/commit/e95dd2e3db6a177ad8af845257c6b6b3038ec0c4))


### Bug Fixes

* **code-tools:** a group kill that finds the group gone is not a failure ([#1028](https://github.com/vymalo/another-adam-rs/issues/1028)) ([09fe38c](https://github.com/vymalo/another-adam-rs/commit/09fe38c6d0a4b5ae1fcbdca5a95212d0f1759756))
* **coder,otel:** the App-mode binary tests' mock serves the git data API; otel test reads docs/metrics.md ([#1026](https://github.com/vymalo/another-adam-rs/issues/1026)) ([518c3f4](https://github.com/vymalo/another-adam-rs/commit/518c3f469b646638f1d533de49c54a740b38373b))
* **dev-stack:** answer the git data API in cgi.sh, so no shell script is new ([#1027](https://github.com/vymalo/another-adam-rs/issues/1027)) ([7ff542d](https://github.com/vymalo/another-adam-rs/commit/7ff542d8e3e7bfb5b35d910b9a417f76b872ce4d))
* **dev-stack:** mock-github makes the git data API commits in git-server so the App e2e can publish ([#1024](https://github.com/vymalo/another-adam-rs/issues/1024)) ([b35686f](https://github.com/vymalo/another-adam-rs/commit/b35686f701c2ca89b5353fb55d807f28cc260d15))
* **lsp:** wait for rust-analyzer's first check run before an empty set is final ([#1022](https://github.com/vymalo/another-adam-rs/issues/1022)) ([2c94cd7](https://github.com/vymalo/another-adam-rs/commit/2c94cd7ba6f34b67858b2f5231484b4c53b1fcbc))
* **store-testkit:** the model lets a pinned claim adopt a run whose owner's lease ran out ([#1020](https://github.com/vymalo/another-adam-rs/issues/1020)) ([ed06181](https://github.com/vymalo/another-adam-rs/commit/ed06181784042f1d174f14d79ea95e7c912de264))


### Documentation

* **roadmap:** backups and MODEL_OAUTH rows match the chart ([#1029](https://github.com/vymalo/another-adam-rs/issues/1029)) ([bbc0d24](https://github.com/vymalo/another-adam-rs/commit/bbc0d249a276d0119b1f1881b735557cae0496c6))
* **roadmap:** MODEL_CA_FILE has no chart value of its own ([#1031](https://github.com/vymalo/another-adam-rs/issues/1031)) ([1a3bb46](https://github.com/vymalo/another-adam-rs/commit/1a3bb46b749e3596bfc4c715b65e2a7658310f78))
* **roadmap:** record the cause of each failed release run ([#1017](https://github.com/vymalo/another-adam-rs/issues/1017)) ([5c3f955](https://github.com/vymalo/another-adam-rs/commit/5c3f95555df6c8e5af6fc7078e6477bdd5a777b7))


### Tests

* **engine:** script the model for either order of the two subagent calls ([#1036](https://github.com/vymalo/another-adam-rs/issues/1036)) ([ade5767](https://github.com/vymalo/another-adam-rs/commit/ade5767bd8a5a91e4ed07c032f6307f52d32d580))
* **process-job:** pick a grandchild that is in the job ([#1034](https://github.com/vymalo/another-adam-rs/issues/1034)) ([c3bf39e](https://github.com/vymalo/another-adam-rs/commit/c3bf39e78346a0fef653a75939235735289b6f48))


### Chores

* **deploy:** bump coder to sha-09fe38c ([431490e](https://github.com/vymalo/another-adam-rs/commit/431490edbbdba350b7023fbec582ea47412551fc))
* **deploy:** bump coder to sha-3416dab ([236ef02](https://github.com/vymalo/another-adam-rs/commit/236ef029e7235309476e52939e8c46adc67e25a4))
* **deploy:** bump coder to sha-835db99 ([4a416ee](https://github.com/vymalo/another-adam-rs/commit/4a416eed1ec59bf192698c92ee7d6ca3859b50bd))
* **deploy:** bump coder to sha-a3c4f62 ([618b571](https://github.com/vymalo/another-adam-rs/commit/618b5715936f9f7186f6a885e39fab015b87ece1))
* **deploy:** bump coder to sha-e95dd2e ([87f473c](https://github.com/vymalo/another-adam-rs/commit/87f473c9c142c4065296422817314a25f4bf7044))
* **deploy:** bump coder to sha-f91e7c5 ([9da2d37](https://github.com/vymalo/another-adam-rs/commit/9da2d37b8f00e002c85ecb4227336470846f1e6e))

## [0.39.4](https://github.com/vymalo/another-adam-rs/compare/v0.39.3...v0.39.4) (2026-12-18)


### Documentation

* **roadmap:** re-read the parity gaps and the roadmap rows against main ([#1015](https://github.com/vymalo/another-adam-rs/issues/1015)) ([6d3b0aa](https://github.com/vymalo/another-adam-rs/commit/6d3b0aaaf9d31a413131114e5161a67077cac270))
* **roadmap:** record the green hooks e2e run on main ([#1014](https://github.com/vymalo/another-adam-rs/issues/1014)) ([656fc52](https://github.com/vymalo/another-adam-rs/commit/656fc52f42a714c20f2d1eca341ffc7b2066e0c1))


### Chores

* **deploy:** bump coder to sha-bad392c ([2476af6](https://github.com/vymalo/another-adam-rs/commit/2476af6a0832053fb6abbbdd580360b56cd6d939))

## [0.39.3](https://github.com/vymalo/another-adam-rs/compare/v0.39.2...v0.39.3) (2026-12-18)


### Chores

* **deploy:** bump coder to sha-ab077ca ([700c575](https://github.com/vymalo/another-adam-rs/commit/700c5750ab63a99735e107ae7ba2fc4e3aaf40a5))

## [0.39.2](https://github.com/vymalo/another-adam-rs/compare/v0.39.1...v0.39.2) (2026-12-18)


### Documentation

* **agents:** point to the aa-hexagonal skill ([#1008](https://github.com/vymalo/another-adam-rs/issues/1008)) ([d2a136f](https://github.com/vymalo/another-adam-rs/commit/d2a136f25b8e2c7ce9c8eed1d413c7fc289ea205))

## [0.39.1](https://github.com/vymalo/another-adam-rs/compare/v0.39.0...v0.39.1) (2026-12-18)


### Documentation

* **crates:** cut the READMEs of adam to adam-env-kubernetes to 400 tokens a page ([#1002](https://github.com/vymalo/another-adam-rs/issues/1002)) ([897d187](https://github.com/vymalo/another-adam-rs/commit/897d187eef904e54e71fe266a9f5d6bc2f54133b))
* **crates:** short pages for adam-model-testkit to adam-workspace ([#1004](https://github.com/vymalo/another-adam-rs/issues/1004)) ([0eadc0f](https://github.com/vymalo/another-adam-rs/commit/0eadc0f40a48b0c5811b543461345c39436e5886))
* **crates:** shorten the READMEs of adam-error to adam-model-responses ([#1005](https://github.com/vymalo/another-adam-rs/issues/1005)) ([a581097](https://github.com/vymalo/another-adam-rs/commit/a5810977a0388fd76c13e87693e08dcefa80f1e3))
* **how-to:** pages of at most 400 tokens for guides, tutorials, explanation and root pages ([#1001](https://github.com/vymalo/another-adam-rs/issues/1001)) ([550a229](https://github.com/vymalo/another-adam-rs/commit/550a2293d3f962604c091acf504cb5940b8245ca))
* **reference:** every reference page at 400 tokens or less ([#1003](https://github.com/vymalo/another-adam-rs/issues/1003)) ([dc5b955](https://github.com/vymalo/another-adam-rs/commit/dc5b955fc56a7c35708bacca7149d56aad1e6d2f))

## [0.39.0](https://github.com/vymalo/another-adam-rs/compare/v0.38.1...v0.39.0) (2026-12-18)


### Features

* **a2a-runtime:** pause and resume in schedules/v1 ([#991](https://github.com/vymalo/another-adam-rs/issues/991)) ([8abc3cb](https://github.com/vymalo/another-adam-rs/commit/8abc3cb20402fffc4b5c1f17698386707ae84aa4))
* **coder:** the CPU guard of run pods: sweep, stop, config, chart (S3-S5) ([#990](https://github.com/vymalo/another-adam-rs/issues/990)) ([b6ff2ba](https://github.com/vymalo/another-adam-rs/commit/b6ff2ba6d7e65e8050f7430ff7342ca66744962e))
* **env-kubernetes:** CPU source port and pure rules of the CPU guard (S1+S2) ([#989](https://github.com/vymalo/another-adam-rs/issues/989)) ([6706a38](https://github.com/vymalo/another-adam-rs/commit/6706a38a44fc8295769f28e5c255d82d63d85697))
* **person:** ask GitHub what the person may do before a clone or a push ([#983](https://github.com/vymalo/another-adam-rs/issues/983)) ([ca1fb11](https://github.com/vymalo/another-adam-rs/commit/ca1fb11a07e920138dddea774c824dd48f987c73))


### Bug Fixes

* **docker:** github-mcp-server built with Go 1.27.5 and x/net v0.64.0, clears CVE-2026-97044, -97047, -97048, -97049, -97053 ([#993](https://github.com/vymalo/another-adam-rs/issues/993)) ([0ef10ef](https://github.com/vymalo/another-adam-rs/commit/0ef10effd21a7d6cb3b462bf8a953fe52293b703))
* **images:** move the workspace image to 1.100.0-e0ada7d, Go 1.27.5 ([#996](https://github.com/vymalo/another-adam-rs/issues/996)) ([76fdd71](https://github.com/vymalo/another-adam-rs/commit/76fdd718a74369b245d62b16bf700246bdc5fd31))


### Refactoring

* **xtask:** port the CI scripts to cargo xtask (first groups) ([#995](https://github.com/vymalo/another-adam-rs/issues/995)) ([d6cb24f](https://github.com/vymalo/another-adam-rs/commit/d6cb24f92c8b8dd511df0a4741889a0ab8183793))
* **xtask:** port the tools/ scripts to cargo xtask ([#997](https://github.com/vymalo/another-adam-rs/issues/997)) ([42e0396](https://github.com/vymalo/another-adam-rs/commit/42e0396aaf219ecdd21c7f9dee940a2a02396d04))


### Documentation

* datasheet cards for the README and the docs home page ([#998](https://github.com/vymalo/another-adam-rs/issues/998)) ([ab077ca](https://github.com/vymalo/another-adam-rs/commit/ab077ca00735d01bdbc2c02e98e9a203c138cdeb))
* drop the links to the old docs/decisions path ([#984](https://github.com/vymalo/another-adam-rs/issues/984)) ([40e3cbf](https://github.com/vymalo/another-adam-rs/commit/40e3cbfc15848a0bf4789f67546954fec163fd6a))
* **roadmap:** the five gaps a client's designs found, and the family items on their own page ([#994](https://github.com/vymalo/another-adam-rs/issues/994)) ([26912bb](https://github.com/vymalo/another-adam-rs/commit/26912bbe63dcb1349bd94db4e1907ed0a03efcb3))


### Continuous Integration

* **embedded-deps:** allow aws-lc-rs in the embedded set ([#985](https://github.com/vymalo/another-adam-rs/issues/985)) ([a161592](https://github.com/vymalo/another-adam-rs/commit/a1615924c8ccd5f2d14b8ff0bb1a6209f9d13d01))


### Chores

* **coder:** move the workspace base to 1.100.0-ad9df5b ([#975](https://github.com/vymalo/another-adam-rs/issues/975)) ([1f48392](https://github.com/vymalo/another-adam-rs/commit/1f483920a5cf3c5fd56e8c3d06e80141371512ba))
* **deploy:** bump coder to sha-40e3cbf ([92e8db3](https://github.com/vymalo/another-adam-rs/commit/92e8db356ebd7b9bc414a8ae690e7d773edd39f2))
* **deploy:** bump coder to sha-42e0396 ([49d2cf2](https://github.com/vymalo/another-adam-rs/commit/49d2cf2752f029c23aaceb1dabd5f1600d6e2841))
* **deploy:** bump coder to sha-58bad60 ([ce7ee4f](https://github.com/vymalo/another-adam-rs/commit/ce7ee4f9ada7ae1b10ccf79c7f69d4f2fa780163))
* **deploy:** bump coder to sha-6706a38 ([9aefadb](https://github.com/vymalo/another-adam-rs/commit/9aefadb750789115cc8b6891bea42b9ac45b2757))
* **deploy:** bump coder to sha-76fdd71 ([229bd80](https://github.com/vymalo/another-adam-rs/commit/229bd80b8d37650ae52cdb2f01743c82c73ee9ee))
* **deploy:** bump coder to sha-8abc3cb ([a5bdcca](https://github.com/vymalo/another-adam-rs/commit/a5bdcca2102a03767b89a2bd2732ad98973321e0))
* **deploy:** bump coder to sha-b6ff2ba ([c3592fa](https://github.com/vymalo/another-adam-rs/commit/c3592fa9b67689e24317d968d6909e57a59f703b))
* **deploy:** bump coder to sha-ca1fb11 ([03c0d97](https://github.com/vymalo/another-adam-rs/commit/03c0d977820e07ec2234699dc09952660051a462))
* **deploy:** bump coder to sha-d6cb24f ([bf9104c](https://github.com/vymalo/another-adam-rs/commit/bf9104c9e32dc1958d9f0889cc9ec38daac2c262))
* Q162 clean-ups (aws-lc docs, decisions links, trivyignore expiry check, unused deps) ([#992](https://github.com/vymalo/another-adam-rs/issues/992)) ([e1950b8](https://github.com/vymalo/another-adam-rs/commit/e1950b899d996d3461597a59253ebdec296afe89))

## [0.38.1](https://github.com/vymalo/another-adam-rs/compare/v0.38.0...v0.38.1) (2026-12-15)


### Bug Fixes

* **a2a:** the phone-direct kind signs a prompt envelope ([#986](https://github.com/vymalo/another-adam-rs/issues/986)) ([3e5dac0](https://github.com/vymalo/another-adam-rs/commit/3e5dac0ef22318dea2b2636a7a5546c71f7eef46))


### Chores

* **deploy:** bump coder to sha-62ee567 ([4917fda](https://github.com/vymalo/another-adam-rs/commit/4917fdab25a86dae2b25fbf57cf62ab7dd02f87b))

## [0.38.0](https://github.com/vymalo/another-adam-rs/compare/v0.37.0...v0.38.0) (2026-12-14)


### Features

* **a2a-runtime:** schedules/v1 calls go through the person gate; a firing carries the person ([#973](https://github.com/vymalo/another-adam-rs/issues/973)) ([2faa174](https://github.com/vymalo/another-adam-rs/commit/2faa174cd8b35b8a4e0c62073cee99396b7e60b1))
* adopt stranded pinned runs, overlap subagent starts, cancel remote tasks ([#970](https://github.com/vymalo/another-adam-rs/issues/970)) ([1432478](https://github.com/vymalo/another-adam-rs/commit/1432478d50e65a26a3a05e668cfdbc810158d27e))
* **audit:** the chat profile registers audit, and audit lines go out as OTLP logs ([#971](https://github.com/vymalo/another-adam-rs/issues/971)) ([45874fb](https://github.com/vymalo/another-adam-rs/commit/45874fbfe7d06482140a5dad208bac9e4eb7c2c3))
* **coder:** opt-in barman-cloud backups of the chart's own database ([#972](https://github.com/vymalo/another-adam-rs/issues/972)) ([f39b091](https://github.com/vymalo/another-adam-rs/commit/f39b0918351dcba370e1115da5c0ccd71f15a5d4))
* **model:** wait out a busy model gateway and ask again ([#979](https://github.com/vymalo/another-adam-rs/issues/979)) ([8be1677](https://github.com/vymalo/another-adam-rs/commit/8be167796ccd8a1b95aad88840f978829dc70b71))
* **workspace:** sweep idle mirrors with MIRROR_IDLE_TTL (off by default) ([#978](https://github.com/vymalo/another-adam-rs/issues/978)) ([90baf53](https://github.com/vymalo/another-adam-rs/commit/90baf53d44e5128d2c0656b1d9660d7bc24462d0))


### Bug Fixes

* **store-postgres:** activity reads the epoch counts in one statement ([#977](https://github.com/vymalo/another-adam-rs/issues/977)) ([8690952](https://github.com/vymalo/another-adam-rs/commit/8690952c15168d7c272a5d8fd1c7d5a62a25edf3)), closes [#968](https://github.com/vymalo/another-adam-rs/issues/968)
* **store-postgres:** probe the killed-consumer test on its own pool ([#980](https://github.com/vymalo/another-adam-rs/issues/980)) ([605ec9f](https://github.com/vymalo/another-adam-rs/commit/605ec9f5d01e65b2011463d4550a3c9003db8170))


### Chores

* **deploy:** bump coder to sha-1432478 ([4458ff2](https://github.com/vymalo/another-adam-rs/commit/4458ff236b5fd97638dab408c27ce7839bc2a341))
* **deploy:** bump coder to sha-45874fb ([1840901](https://github.com/vymalo/another-adam-rs/commit/184090131bd875e8945bf43539ac30a4cb343be9))
* **deploy:** bump coder to sha-605ec9f ([92b1d34](https://github.com/vymalo/another-adam-rs/commit/92b1d3423391684ecebb6a35a17a98bbf4278980))
* **deploy:** bump coder to sha-8690952 ([8d77dee](https://github.com/vymalo/another-adam-rs/commit/8d77deea08203a88ec90998acdd6d685c2bfbdf0))
* **deploy:** bump coder to sha-abdbd67 ([1a34964](https://github.com/vymalo/another-adam-rs/commit/1a34964146e7d8107bc58fcceb4ee9c5e62284fd))

## [0.37.0](https://github.com/vymalo/another-adam-rs/compare/v0.36.0...v0.37.0) (2026-12-14)


### ⚠ BREAKING CHANGES

* **coder:** another-agentic-platform reads this label and must follow in its pin slice.

### Features

* **coder:** subPath on every work mount, run pods labelled managed-by adam-agent ([#967](https://github.com/vymalo/another-adam-rs/issues/967)) ([66b476d](https://github.com/vymalo/another-adam-rs/commit/66b476d6be44a684358142e355a187bfb0c14de7))
* **store:** count open runs by replay epoch in SQLite, PostgreSQL and MongoDB (ANR-1575) ([#965](https://github.com/vymalo/another-adam-rs/issues/965)) ([3b8c96c](https://github.com/vymalo/another-adam-rs/commit/3b8c96c925ba85eb28e6c60ddecf569127d398b3))
* **windows:** the pipe client checks who owns the server, console-close shutdown, owner-only slot ACL ([#969](https://github.com/vymalo/another-adam-rs/issues/969)) ([1138537](https://github.com/vymalo/another-adam-rs/commit/11385371ef144221ba8a404bb61a2602895b89f3))


### Chores

* **deploy:** bump coder to sha-3b8c96c ([d64f931](https://github.com/vymalo/another-adam-rs/commit/d64f931a8122cca35e9079fa11076e783baa376e))
* **deploy:** bump coder to sha-5f9e376 ([0c880e1](https://github.com/vymalo/another-adam-rs/commit/0c880e1711da22f89152a5ccfb704f0d5c7d8edc))
* **deploy:** bump coder to sha-66b476d ([66dd64b](https://github.com/vymalo/another-adam-rs/commit/66dd64bee8dedb964b2b3b9773f437871f2c9fba))

## [0.36.0](https://github.com/vymalo/another-adam-rs/compare/v0.35.0...v0.36.0) (2026-12-13)


### Features

* **service:** serve the open runs of one revision on /internal/activity/revision ([#962](https://github.com/vymalo/another-adam-rs/issues/962)) ([b913f47](https://github.com/vymalo/another-adam-rs/commit/b913f4764c7d2740f1cd144978b5297eeed61f10))


### Documentation

* **roadmap:** bring the roadmap up to date with 2026-12-13 ([#964](https://github.com/vymalo/another-adam-rs/issues/964)) ([60b9284](https://github.com/vymalo/another-adam-rs/commit/60b9284361a9cdc2d41866337c424ef8dc7888d2))


### Chores

* **deploy:** bump coder to sha-db25498 ([701891b](https://github.com/vymalo/another-adam-rs/commit/701891ba64ebcf4b1d427521f3369b1d3ddc8fd4))

## [0.35.0](https://github.com/vymalo/another-adam-rs/compare/v0.34.0...v0.35.0) (2026-12-13)


### Features

* **coder:** a kind scenario and storage guidance for per-person git mirrors ([#122](https://github.com/vymalo/another-adam-rs/issues/122), slice 2) ([#961](https://github.com/vymalo/another-adam-rs/issues/961)) ([db25498](https://github.com/vymalo/another-adam-rs/commit/db254980c4fe9a0c0dbee4058a659168fa066069))
* **coder:** redo or resume the repository setup after a coder restart (ADR 0052) ([#956](https://github.com/vymalo/another-adam-rs/issues/956)) ([96624d7](https://github.com/vymalo/another-adam-rs/commit/96624d741f276648b8b68fbcfeaa0a2b6670a8fc))
* **deploy:** render runPods.workspaceImage and admit it in the run-pod policy ([#955](https://github.com/vymalo/another-adam-rs/issues/955)) ([e231ca9](https://github.com/vymalo/another-adam-rs/commit/e231ca97886e725850f4d9d166e6235fcf850781))
* **hooks:** the coder registers the audit plugin and a dev program vetoes every push (ADR 0050) ([#958](https://github.com/vymalo/another-adam-rs/issues/958)) ([807b26e](https://github.com/vymalo/another-adam-rs/commit/807b26e5fa25d03576b487a582a037910f2b2daf))
* **workspace:** a git mirror for each verified person ([#122](https://github.com/vymalo/another-adam-rs/issues/122)) ([#960](https://github.com/vymalo/another-adam-rs/issues/960)) ([4720dc3](https://github.com/vymalo/another-adam-rs/commit/4720dc3aa0dd42f616cf0bc5a7de4b5522e441bf))


### Bug Fixes

* **dev-stack:** the coder's last answer spans 1500 ms, not the 1000 ms its test requires ([#953](https://github.com/vymalo/another-adam-rs/issues/953)) ([e615a81](https://github.com/vymalo/another-adam-rs/commit/e615a81ec3d68fe355ed865bdb29fdb4207db40e))
* **workspace:** a Windows listing never misses a change; refuse a drive-only file URL ([#959](https://github.com/vymalo/another-adam-rs/issues/959)) ([e97587f](https://github.com/vymalo/another-adam-rs/commit/e97587f1b93f481f7341b9cfafe83268406d5092))


### Tests

* **a2a:** hold the tasks the conformance test means to hold ([#957](https://github.com/vymalo/another-adam-rs/issues/957)) ([c68ad82](https://github.com/vymalo/another-adam-rs/commit/c68ad828946005d1c04e7ffa19167999a7d25adb))


### Chores

* **deploy:** bump coder to sha-4720dc3 ([0aa91b6](https://github.com/vymalo/another-adam-rs/commit/0aa91b666b893aa21033562b4c8a4598084196c4))
* **deploy:** bump coder to sha-807b26e ([70cde66](https://github.com/vymalo/another-adam-rs/commit/70cde66fe2affddbd831fdfa95ed3401803afa84))
* **deploy:** bump coder to sha-c68ad82 ([fadc757](https://github.com/vymalo/another-adam-rs/commit/fadc75761686c848ae52c76da28fdc0580596108))
* **deploy:** bump coder to sha-e231ca9 ([7d3b640](https://github.com/vymalo/another-adam-rs/commit/7d3b6402cf116825bb4014971f65a786ae24d8bb))
* **deploy:** bump coder to sha-e360f71 ([9f85dc1](https://github.com/vymalo/another-adam-rs/commit/9f85dc1445d28bb00c2d7242a8040e04ca50c331))
* **deploy:** bump coder to sha-e615a81 ([6cc6542](https://github.com/vymalo/another-adam-rs/commit/6cc6542ed5f4d56b42a24c13281110c58b3017c2))
* **deploy:** bump coder to sha-e97587f ([5b77d56](https://github.com/vymalo/another-adam-rs/commit/5b77d5673c36ee05ec85ee34af26fd0ef2a311e6))

## [0.34.0](https://github.com/vymalo/another-adam-rs/compare/v0.33.0...v0.34.0) (2026-12-13)


### Features

* **coder:** a repository's containerEnv and remoteEnv are run pod variables (ADR 0052) ([#945](https://github.com/vymalo/another-adam-rs/issues/945)) ([d38a115](https://github.com/vymalo/another-adam-rs/commit/d38a115329d9f4aa7e893dedbe882feb08e7d1a3))
* **coder:** the pinned workspace image is the default dev container of an opted-in repository (ADR 0052) ([#946](https://github.com/vymalo/another-adam-rs/issues/946)) ([88298a6](https://github.com/vymalo/another-adam-rs/commit/88298a60c98722e90a72007d29730c47862b5a0e))
* **coder:** use_repository_environment runs the lifecycle commands (ADR 0052) ([#944](https://github.com/vymalo/another-adam-rs/issues/944)) ([30bcf08](https://github.com/vymalo/another-adam-rs/commit/30bcf08958d8fe9e7382ca8fa202b5026f8880ec))
* **confine:** an engine-process profile that confines the calling process ([#937](https://github.com/vymalo/another-adam-rs/issues/937)) ([59a0d7b](https://github.com/vymalo/another-adam-rs/commit/59a0d7b894660ce3cd0bf96a2aaf8ddb17c4f408))
* **git-sandbox:** a Job Object holds a command on Windows (slice 3 of [#783](https://github.com/vymalo/another-adam-rs/issues/783)) ([#948](https://github.com/vymalo/another-adam-rs/issues/948)) ([907e5c1](https://github.com/vymalo/another-adam-rs/commit/907e5c14b9d91b0b7dd91973b181dcbd14e57d73))
* **git-sandbox:** open the directory beneath a root on Windows (slice 4 of [#783](https://github.com/vymalo/another-adam-rs/issues/783)) ([#949](https://github.com/vymalo/another-adam-rs/issues/949)) ([2a4b00e](https://github.com/vymalo/another-adam-rs/commit/2a4b00e2b198d3582e1e19bd4b02aaab9d1e3042))
* **git-sandbox:** OS strings on the wire and the executable check on Windows (slice 2 of [#783](https://github.com/vymalo/another-adam-rs/issues/783)) ([#947](https://github.com/vymalo/another-adam-rs/issues/947)) ([b88697d](https://github.com/vymalo/another-adam-rs/commit/b88697d33c27f0ae810c5375eacd1776c1273487))
* **git-sandbox:** the transport is a trait, with a Unix socket and a Windows named pipe ([#943](https://github.com/vymalo/another-adam-rs/issues/943)) ([1a8b167](https://github.com/vymalo/another-adam-rs/commit/1a8b1676bca56801f934884613793e19f8876447))
* **person:** the coder verifies the person's signed assertion (identity/v1) ([#940](https://github.com/vymalo/another-adam-rs/issues/940)) ([996e858](https://github.com/vymalo/another-adam-rs/commit/996e858af2a500106115ed1ff55e2a90c4b2a417)), closes [#121](https://github.com/vymalo/another-adam-rs/issues/121)
* **runtime:** a call's usage says how big the tool list it sent was ([#938](https://github.com/vymalo/another-adam-rs/issues/938)) ([6e355d5](https://github.com/vymalo/another-adam-rs/commit/6e355d5eb8dfeda698dd54fb61f96cc3d46c8f29))
* **workspace:** adam-workspace compiles and runs its tests on Windows (slice 7 of [#783](https://github.com/vymalo/another-adam-rs/issues/783)) ([#952](https://github.com/vymalo/another-adam-rs/issues/952)) ([b34b62b](https://github.com/vymalo/another-adam-rs/commit/b34b62b301b195ea47fb249b7ba3b645b7573efb))
* **workspace:** the disk budget and the listing stamp run on Windows (slice 6 of [#783](https://github.com/vymalo/another-adam-rs/issues/783)) ([#951](https://github.com/vymalo/another-adam-rs/issues/951)) ([26f5b9a](https://github.com/vymalo/another-adam-rs/commit/26f5b9aa83ca7fb29516fa4c81517cd0a50fd180))
* **workspace:** the slot directory opens beneath a handle on Windows (slice 5 of [#783](https://github.com/vymalo/another-adam-rs/issues/783)) ([#950](https://github.com/vymalo/another-adam-rs/issues/950)) ([c393b12](https://github.com/vymalo/another-adam-rs/commit/c393b1224cf7f48b89ca527f4b38f75e2d08ceca))


### Bug Fixes

* **confine:** a read grant inside a home folder is allowed; the home folder itself is not ([#941](https://github.com/vymalo/another-adam-rs/issues/941)) ([9458922](https://github.com/vymalo/another-adam-rs/commit/94589229dba00490a7dba527ee939b12ec8e657c))
* rustdoc, the musl agent image and the confine test on main ([#942](https://github.com/vymalo/another-adam-rs/issues/942)) ([af82966](https://github.com/vymalo/another-adam-rs/commit/af8296684972bc288dec9c0dcd1bfc970bcee75e))


### Chores

* **deploy:** bump coder to sha-26f5b9a ([b98ef13](https://github.com/vymalo/another-adam-rs/commit/b98ef13f27503a6d318e1cfac9a78444cb8e068c))
* **deploy:** bump coder to sha-2a4b00e ([a58813d](https://github.com/vymalo/another-adam-rs/commit/a58813d316ac0763373230903b40d9fcea842093))
* **deploy:** bump coder to sha-30bcf08 ([507a4d1](https://github.com/vymalo/another-adam-rs/commit/507a4d13a627ded8b940b251e4f20f1ef3bb5f43))
* **deploy:** bump coder to sha-6e355d5 ([95afd15](https://github.com/vymalo/another-adam-rs/commit/95afd154389c5bd29a9affccc6a3cced453165ce))
* **deploy:** bump coder to sha-88298a6 ([ffb52ef](https://github.com/vymalo/another-adam-rs/commit/ffb52efc9cee31a2a4bacee36528f1410f20f156))
* **deploy:** bump coder to sha-907e5c1 ([ee0b1d0](https://github.com/vymalo/another-adam-rs/commit/ee0b1d0693344a9c0948b0570178995a190e7dc3))
* **deploy:** bump coder to sha-9fffe1e ([1854931](https://github.com/vymalo/another-adam-rs/commit/1854931a081b9bc925a2c5a4d11dba039ae55286))
* **deploy:** bump coder to sha-af82966 ([87fe7de](https://github.com/vymalo/another-adam-rs/commit/87fe7de0c939335a7641bb5d605dc18b34a45ae1))
* **deploy:** bump coder to sha-c393b12 ([b447a1d](https://github.com/vymalo/another-adam-rs/commit/b447a1dc6a75d2766afbf0ad8bbabc9ac88e4a98))
* **deploy:** bump coder to sha-d38a115 ([5b1c9cc](https://github.com/vymalo/another-adam-rs/commit/5b1c9cc2146b69f157f92840772c2b7a9f0224e1))

## [0.33.0](https://github.com/vymalo/another-adam-rs/compare/v0.32.0...v0.33.0) (2026-12-12)


### Features

* **engine:** a host can define its own tool groups ([#934](https://github.com/vymalo/another-adam-rs/issues/934)) ([61150cb](https://github.com/vymalo/another-adam-rs/commit/61150cbc782a38521d40d062b349b39b56aa554e))


### Bug Fixes

* **assembly:** find_tools loads only the groups close to the best match ([#936](https://github.com/vymalo/another-adam-rs/issues/936)) ([34f1702](https://github.com/vymalo/another-adam-rs/commit/34f17022c668f1a973c10c4cbb6ac0051a4de48e))


### Chores

* **deploy:** bump coder to sha-61150cb ([0a56158](https://github.com/vymalo/another-adam-rs/commit/0a56158ba1eb6b20d696e8df50f72892c73d4f6c))
* **deploy:** bump coder to sha-7c9644f ([8a80cb3](https://github.com/vymalo/another-adam-rs/commit/8a80cb3c2ceb515569272e1440bc78bd4451aa49))

## [0.32.0](https://github.com/vymalo/another-adam-rs/compare/v0.31.0...v0.32.0) (2026-12-11)


### Features

* **confine:** the app's own git runs in the local agent's sandbox, network off, and fails closed ([#920](https://github.com/vymalo/another-adam-rs/issues/920)) ([506111c](https://github.com/vymalo/another-adam-rs/commit/506111cf178256ae927c62b13e7ee97055ee9bcc))


### Bug Fixes

* **confine:** the person's own cargo config may be a link, the project's may not ([#929](https://github.com/vymalo/another-adam-rs/issues/929)) ([5a5a2cd](https://github.com/vymalo/another-adam-rs/commit/5a5a2cdb20fd3838347d01735cec4207144bd916))
* **model-responses:** late tools and words reach only endpoints that declare them ([#933](https://github.com/vymalo/another-adam-rs/issues/933)) ([43198f2](https://github.com/vymalo/another-adam-rs/commit/43198f2a3294e99bd98d1dc08c2efeee2ed07214))
* **tools:** the stronger run leaves the pooler suite to its own job ([#932](https://github.com/vymalo/another-adam-rs/issues/932)) ([bc73250](https://github.com/vymalo/another-adam-rs/commit/bc73250f8ecfa01c2a94c9b5d934200291578afa))


### Chores

* **deploy:** bump coder to sha-0daf9d3 ([4e49e3a](https://github.com/vymalo/another-adam-rs/commit/4e49e3a00b44ec6f461e27b8ff4721369e967f99))
* **deploy:** bump coder to sha-506111c ([3e65a72](https://github.com/vymalo/another-adam-rs/commit/3e65a720eb8d1e68ae45eb17cd99eac94cfa8dda))
* **deploy:** bump coder to sha-5a5a2cd ([993775a](https://github.com/vymalo/another-adam-rs/commit/993775ad38bcbc36cc48bd2e5e417b02e51eecba))
* **deploy:** bump coder to sha-6af06d4 ([dba090e](https://github.com/vymalo/another-adam-rs/commit/dba090e9b112550c4d0203a84ee8298c14ba7b21))

## [0.31.0](https://github.com/vymalo/another-adam-rs/compare/v0.30.1...v0.31.0) (2026-12-11)


### Features

* **assembly:** web_fetch loads with web_search in the web group of a searchable agent ([#923](https://github.com/vymalo/another-adam-rs/issues/923)) ([672944c](https://github.com/vymalo/another-adam-rs/commit/672944c47fbff54e1d10451fc5b3ea0b41f8699f))
* **model-responses:** a request with tools says parallel_tool_calls true ([#925](https://github.com/vymalo/another-adam-rs/issues/925)) ([6af06d4](https://github.com/vymalo/another-adam-rs/commit/6af06d4cbc9e7b4c7fad5915dc17af4f4046b36f))
* the local agent's commands run up to a host's limit, a failed command ends its step failed, and a screen with no catalog is not offered show ([#926](https://github.com/vymalo/another-adam-rs/issues/926)) ([3e02f47](https://github.com/vymalo/another-adam-rs/commit/3e02f4771aefbf5c8ab94536ca8b4c7a7c729eee))


### Bug Fixes

* **confine:** cargo builds in the sandbox despite the person's cargo config; a login shell runs none of the machine's startup files ([#927](https://github.com/vymalo/another-adam-rs/issues/927)) ([86af826](https://github.com/vymalo/another-adam-rs/commit/86af8268a603454785f9d35d4065de57f6af7398))
* **llm-agent:** the calls of one reply that need the person's yes are asked one after another ([#928](https://github.com/vymalo/another-adam-rs/issues/928)) ([06eeded](https://github.com/vymalo/another-adam-rs/commit/06eeded7892c817b03cb7e6927cb753ceefc9989))


### Documentation

* write down the three known gaps of child runs ([#921](https://github.com/vymalo/another-adam-rs/issues/921)) ([1604d1a](https://github.com/vymalo/another-adam-rs/commit/1604d1a460a878182945244586804521612b2a06))


### Tests

* **store-postgres:** run the store suites behind PgBouncer in transaction mode ([#924](https://github.com/vymalo/another-adam-rs/issues/924)) ([8a32685](https://github.com/vymalo/another-adam-rs/commit/8a326850528fbbae309f284e3d7c43d9bef48ed7))


### Chores

* **deploy:** bump coder to sha-672944c ([2f95883](https://github.com/vymalo/another-adam-rs/commit/2f958831cc1a3ce093a9adb34095ee9f972cd367))
* **deploy:** bump coder to sha-9ac9755 ([668fb72](https://github.com/vymalo/another-adam-rs/commit/668fb72e9e636181b97cbd9553da8f00bcab4a37))

## [0.30.1](https://github.com/vymalo/another-adam-rs/compare/v0.30.0...v0.30.1) (2026-12-11)


### Bug Fixes

* **assembly:** a small window leaves an answer; one that cannot is refused at start ([#916](https://github.com/vymalo/another-adam-rs/issues/916)) ([48db79f](https://github.com/vymalo/another-adam-rs/commit/48db79f85c4a2d90b5cbf070dfb8333de8c4b2e5))
* **confine:** the one variable a coverage build's helper adds to the sandbox ([#918](https://github.com/vymalo/another-adam-rs/issues/918)) ([8b13e4e](https://github.com/vymalo/another-adam-rs/commit/8b13e4e03d550b19a5c8e229ec839e5dd4825fb9))


### Chores

* **deploy:** bump coder to sha-70da728 ([9510626](https://github.com/vymalo/another-adam-rs/commit/9510626b16a03dfea6cb8a98cc0f46b2e6ed65d8))

## [0.30.0](https://github.com/vymalo/another-adam-rs/compare/v0.29.0...v0.30.0) (2026-12-10)


### Features

* **assembly:** find_tools, one search over every group of a searchable agent ([#908](https://github.com/vymalo/another-adam-rs/issues/908)) ([0587e04](https://github.com/vymalo/another-adam-rs/commit/0587e04a7004fbdaa70b2deccec123a9f13ed12f))
* **chart:** the deployment's hook programs mount from a ConfigMap (ADR 0050 P3) ([#910](https://github.com/vymalo/another-adam-rs/issues/910)) ([4424b0b](https://github.com/vymalo/another-adam-rs/commit/4424b0bd2438e18b4fb46f7ab65972b1abd8d652))
* **coder:** use_repository_environment names the digest the node pulled (ADR 0052) ([#912](https://github.com/vymalo/another-adam-rs/issues/912)) ([67a85da](https://github.com/vymalo/another-adam-rs/commit/67a85da2a9fa5b5e40bb0e881e254816af6deb6e))
* **confine:** a command sandbox for the local agent ([#901](https://github.com/vymalo/another-adam-rs/issues/901)) ([1b63d7e](https://github.com/vymalo/another-adam-rs/commit/1b63d7e09be206ad3ddc6d03b396305d70f8a11c))
* **engine:** list_files, find_files and search_files for the local agent ([#914](https://github.com/vymalo/another-adam-rs/issues/914)) ([4105dc3](https://github.com/vymalo/another-adam-rs/commit/4105dc3fec9f847fcbf31f74a68e42f25b9e2dd9))


### Bug Fixes

* **a2a:** read a picked model's reasoning level and list reasoning/v1 for it ([#907](https://github.com/vymalo/another-adam-rs/issues/907)) ([49730d3](https://github.com/vymalo/another-adam-rs/commit/49730d31ddd4fa048085bd93fb8b87d048a0fbfb))
* **engine:** a stream opened on a run that already waits starts with a snapshot of it ([#913](https://github.com/vymalo/another-adam-rs/issues/913)) ([17ba9b5](https://github.com/vymalo/another-adam-rs/commit/17ba9b5129e2f57f2692bcf5a8a97df112c83466))


### Documentation

* move the MCP servers section of the embed guide to its own page ([#915](https://github.com/vymalo/another-adam-rs/issues/915)) ([44c54f1](https://github.com/vymalo/another-adam-rs/commit/44c54f19a51c16e1750992bfa20006a5c58a7b60))


### Continuous Integration

* cap the branch-delete cleanup at the delete run's creation time ([#917](https://github.com/vymalo/another-adam-rs/issues/917)) ([81fcc6a](https://github.com/vymalo/another-adam-rs/commit/81fcc6af3c9f45bc28a32a80c30350aaf72e457f))


### Chores

* **deploy:** bump coder to sha-17ba9b5 ([8c24ee5](https://github.com/vymalo/another-adam-rs/commit/8c24ee5d1e8376e8b8db9b2948f9d39b3ca7de93))
* **deploy:** bump coder to sha-1b63d7e ([ac4ea81](https://github.com/vymalo/another-adam-rs/commit/ac4ea81a38bd7ecd43e02147fa4151f37b4ba910))
* **deploy:** bump coder to sha-4424b0b ([f10b904](https://github.com/vymalo/another-adam-rs/commit/f10b904bfaf77732b1bba9ccf3e97a917a1b87f1))
* **deploy:** bump coder to sha-67a85da ([e2d49a5](https://github.com/vymalo/another-adam-rs/commit/e2d49a502586a804d249d43acde2e728d5c51809))
* **deploy:** bump coder to sha-a41dff6 ([d35eef4](https://github.com/vymalo/another-adam-rs/commit/d35eef43207cd97eb81c6c4afad2e3a1422d3654))

## [0.29.0](https://github.com/vymalo/another-adam-rs/compare/v0.28.0...v0.29.0) (2026-12-10)


### Features

* **assembly:** an agent that declares no subagent has one, general, a copy of itself ([#900](https://github.com/vymalo/another-adam-rs/issues/900)) ([1568a0d](https://github.com/vymalo/another-adam-rs/commit/1568a0db08098ef7e87a2cbf1ab05ad09b97adb6))


### Bug Fixes

* **assembly:** main compiles again: the copy's left-out arguments ([#905](https://github.com/vymalo/another-adam-rs/issues/905)) ([8b1c3e3](https://github.com/vymalo/another-adam-rs/commit/8b1c3e3688d8629bf8a40affc46eeb77486715d9))
* **assembly:** the duplicate tests and the stale root-guide assertion from [#900](https://github.com/vymalo/another-adam-rs/issues/900)'s merge ([#906](https://github.com/vymalo/another-adam-rs/issues/906)) ([dc5064d](https://github.com/vymalo/another-adam-rs/commit/dc5064d497cc87fe15d8e8d59fcde25afcec1427))
* **engine:** the local agent's tool descriptions name only tools it is offered ([#903](https://github.com/vymalo/another-adam-rs/issues/903)) ([38f7ab9](https://github.com/vymalo/another-adam-rs/commit/38f7ab9d9eb9adb1a681f4dce8ced2f9fba64000))
* **llm-agent:** a call never carries a reasoning level its model does not declare ([#902](https://github.com/vymalo/another-adam-rs/issues/902)) ([f89fda5](https://github.com/vymalo/another-adam-rs/commit/f89fda51d3f58380db465bf24e3eb29a60bbe71f))


### Documentation

* **roadmap:** [#119](https://github.com/vymalo/another-adam-rs/issues/119) and [#123](https://github.com/vymalo/another-adam-rs/issues/123) are done; the next step is [#121](https://github.com/vymalo/another-adam-rs/issues/121) ([#909](https://github.com/vymalo/another-adam-rs/issues/909)) ([70141e9](https://github.com/vymalo/another-adam-rs/commit/70141e983651ecdff73babd56e9044fe202f5e5b))


### Chores

* **deploy:** bump coder to sha-880fad7 ([7bccfb7](https://github.com/vymalo/another-adam-rs/commit/7bccfb7b8c0129953cc8a21b2b4c23c2035c326b))
* **deploy:** bump coder to sha-8b1c3e3 ([fe7ea8f](https://github.com/vymalo/another-adam-rs/commit/fe7ea8f0cba8fa86cbc87378022746048862b622))
* **deploy:** bump coder to sha-dc5064d ([23099ae](https://github.com/vymalo/another-adam-rs/commit/23099aefc1bab23614d7a365c236e5be75e53995))

## [0.28.0](https://github.com/vymalo/another-adam-rs/compare/v0.27.0...v0.28.0) (2026-12-10)


### ⚠ BREAKING CHANGES

* **workspace:** adam_workspace::{GitHub, GitHubApp, AppKey, AppOwners, Installation, MAX_CACHED_INSTALLATIONS, testing} and the `github` feature are gone; use adam-code-host-github.

### Features

* **engine:** a Say carries a reasoning level, checked against its run's model ([#893](https://github.com/vymalo/another-adam-rs/issues/893)) ([c5d973f](https://github.com/vymalo/another-adam-rs/commit/c5d973f7bb67d77a4026d6d0b1362f21e51158c1))
* **llm-agent:** every agent has a built-in current_time tool ([#897](https://github.com/vymalo/another-adam-rs/issues/897)) ([618a832](https://github.com/vymalo/another-adam-rs/commit/618a832f6b2eae4b65f5dbe4340a6962260a206a))


### Bug Fixes

* **coder:** name the install command that works without npm ([#882](https://github.com/vymalo/another-adam-rs/issues/882)) ([e12f04b](https://github.com/vymalo/another-adam-rs/commit/e12f04b65cc204c00c459ff1ce625cd1209b6ff5))
* **docs:** rustdoc links without features; refresh the roadmap rows ([#885](https://github.com/vymalo/another-adam-rs/issues/885)) ([8b80b5f](https://github.com/vymalo/another-adam-rs/commit/8b80b5f30e86318874fbc58ac8d1afe3ccffb4d9))
* **git-sandbox:** bind the socket without changing the process umask ([#888](https://github.com/vymalo/another-adam-rs/issues/888)) ([84b9b0f](https://github.com/vymalo/another-adam-rs/commit/84b9b0f4eb9b0f35466117ec5bf41a86e7828e58))
* **model-responses:** chain only while the gateway echoes previous_response_id ([#896](https://github.com/vymalo/another-adam-rs/issues/896)) ([e61daac](https://github.com/vymalo/another-adam-rs/commit/e61daaccc6fbbcb46562a4cb50e8b93a7622134f))


### Refactoring

* adam-service config and the two stores' lib.rs become module trees ([#895](https://github.com/vymalo/another-adam-rs/issues/895)) ([acc7d05](https://github.com/vymalo/another-adam-rs/commit/acc7d056b74cfeca79ed18c2908d89b85b1d0af3))
* **coder:** move the language-server client into its own crate adam-lsp ([#892](https://github.com/vymalo/another-adam-rs/issues/892)) ([5013c10](https://github.com/vymalo/another-adam-rs/commit/5013c10298ad12f58e797614feb9f8c9f51e8735))
* **llm-agent:** split agent.rs and conversation.rs into module trees ([#891](https://github.com/vymalo/another-adam-rs/issues/891)) ([d0aa291](https://github.com/vymalo/another-adam-rs/commit/d0aa291d75ecf491dfcf520a5b2e9b20382e82bf))
* **workspace:** move the GitHub code host into adam-code-host-github ([#894](https://github.com/vymalo/another-adam-rs/issues/894)) ([be08a1b](https://github.com/vymalo/another-adam-rs/commit/be08a1bbfff132b623c8d08db14cfc5b4c192446))


### Documentation

* **architecture:** describe every building block and the cross-cutting concepts ([#890](https://github.com/vymalo/another-adam-rs/issues/890)) ([8dc3512](https://github.com/vymalo/another-adam-rs/commit/8dc35128a2adab50aae7c3b3a03bb78fcaef5016))
* **roadmap:** record the read release failures and the built pruning (ADAM-10) ([#889](https://github.com/vymalo/another-adam-rs/issues/889)) ([84ed1dc](https://github.com/vymalo/another-adam-rs/commit/84ed1dc98f59abbfdbce91574832e2231ed2616e))
* **roadmap:** the crates by concern, and where it stands on 2026-12-10 ([#899](https://github.com/vymalo/another-adam-rs/issues/899)) ([e5b4dd8](https://github.com/vymalo/another-adam-rs/commit/e5b4dd85a30106c4b84778da4e91e643f0264da3))
* **roadmap:** the device signature is accepted; adam signs no model request ([#886](https://github.com/vymalo/another-adam-rs/issues/886)) ([6b61790](https://github.com/vymalo/another-adam-rs/commit/6b617905e630e0ad7e0a5852fa3774a9d71ea04d))
* **roadmap:** the Windows engine ([#783](https://github.com/vymalo/another-adam-rs/issues/783), ADR 0114), the 0.27.0 packages and the waiting 0.28.0 ([#898](https://github.com/vymalo/another-adam-rs/issues/898)) ([f4f6503](https://github.com/vymalo/another-adam-rs/commit/f4f6503a7696417bbd6d6f0e22e259dc8b781798))


### Tests

* **coder:** fail the run-pods no-npm step when the exec fails ([#881](https://github.com/vymalo/another-adam-rs/issues/881)) ([9d2e72d](https://github.com/vymalo/another-adam-rs/commit/9d2e72db49968ad1799fb3496c18077f1d832b35))


### Continuous Integration

* fail when the pinned workspace image is not signed ([#884](https://github.com/vymalo/another-adam-rs/issues/884)) ([66b0215](https://github.com/vymalo/another-adam-rs/commit/66b021552e6a36bf65c85bcd2b69d269d4983052))
* **release:** run the adam-agent smoke and tap only after a successful publish ([#887](https://github.com/vymalo/another-adam-rs/issues/887)) ([d662c0e](https://github.com/vymalo/another-adam-rs/commit/d662c0e17c98f0a3b15cb82bd7d6007f43993e45))


### Chores

* **deploy:** bump coder to sha-3048fcb ([9183c0c](https://github.com/vymalo/another-adam-rs/commit/9183c0cefee8685c33be6a5fd3fb4ec255c3a3c4))
* **deploy:** bump coder to sha-5013c10 ([b7d9e3c](https://github.com/vymalo/another-adam-rs/commit/b7d9e3ce585cc88814dc93d30bcad878232a93a3))
* **deploy:** bump coder to sha-618a832 ([4869554](https://github.com/vymalo/another-adam-rs/commit/4869554ceed5ddc6a14582a26936003d1d738caf))
* **deploy:** bump coder to sha-66b0215 ([4283418](https://github.com/vymalo/another-adam-rs/commit/4283418d2dfec6326dff8ba772f31d20224157a9))
* **deploy:** bump coder to sha-84b9b0f ([913c0e7](https://github.com/vymalo/another-adam-rs/commit/913c0e7336b64b56f81761726759f3fd066c1a13))
* **deploy:** bump coder to sha-8b80b5f ([54ab612](https://github.com/vymalo/another-adam-rs/commit/54ab612b7aa87f4f9ec1acd69f1f6b9625b9a583))
* **deploy:** bump coder to sha-9d2e72d ([ef785f1](https://github.com/vymalo/another-adam-rs/commit/ef785f17a6beb48541c0837e0d642021039e293c))
* **deploy:** bump coder to sha-acc7d05 ([119318e](https://github.com/vymalo/another-adam-rs/commit/119318eb4c660684108bf7b8ad12b93df87ceb51))
* **deploy:** bump coder to sha-be08a1b ([b558c0e](https://github.com/vymalo/another-adam-rs/commit/b558c0e4bdc43bde713e6fbe5311e414cba15ebe))
* **deploy:** bump coder to sha-c5d973f ([63777e3](https://github.com/vymalo/another-adam-rs/commit/63777e3ab7039ec0337c60cbed71309b5a3b1799))
* **deploy:** bump coder to sha-d0aa291 ([4cc0596](https://github.com/vymalo/another-adam-rs/commit/4cc05965136c3c52430336686e09e61554d0fa5f))
* **deploy:** bump coder to sha-d662c0e ([84aecd9](https://github.com/vymalo/another-adam-rs/commit/84aecd90a0833808e9f7fcbdc97b07f682b4c457))
* **deploy:** bump coder to sha-e12f04b ([b8d6723](https://github.com/vymalo/another-adam-rs/commit/b8d67232e8973eabac2eb633dee0d2d6bf454abc))
* **deploy:** bump coder to sha-e61daac ([b64dbca](https://github.com/vymalo/another-adam-rs/commit/b64dbcac508fd3777dc51d7903c51da9c89b6811))

## [0.27.0](https://github.com/vymalo/another-adam-rs/compare/v0.26.0...v0.27.0) (2026-12-08)


### Features

* **assembly:** a lean agent loads the conversation's attached tools with a searchable load__group__mine (ADR 0066 S2) ([#878](https://github.com/vymalo/another-adam-rs/issues/878)) ([a03c710](https://github.com/vymalo/another-adam-rs/commit/a03c710397b157af70b4cfdbf2a2cf72888531de))
* **model-pick:** the card names the agent's own model and each model's levels ([#873](https://github.com/vymalo/another-adam-rs/issues/873)) ([76a58bb](https://github.com/vymalo/another-adam-rs/commit/76a58bb518da806fdbc9460ec2d9c8d5d8bdb66a))
* **ui:** a relayed tool the endpoint lists with loading eager stays in a lean agent's first request (ADR 0066 S2) ([#879](https://github.com/vymalo/another-adam-rs/issues/879)) ([b7d75a2](https://github.com/vymalo/another-adam-rs/commit/b7d75a23eda5f377822855cbb398a7f6304b3418))


### Bug Fixes

* **model-pick:** name the agent's own model defaultModel, not default ([#875](https://github.com/vymalo/another-adam-rs/issues/875)) ([1d7318c](https://github.com/vymalo/another-adam-rs/commit/1d7318ce218f0316eb8a041899351c8c8290298e))
* **ui:** keep a question's bound when the model writes it as the other type the tool allows ([#872](https://github.com/vymalo/another-adam-rs/issues/872)) ([d0bf83f](https://github.com/vymalo/another-adam-rs/commit/d0bf83f9c70edba4d6221a53297f910449fb722e))


### Documentation

* **assembly:** link AttachedGroup to ADR 0066, not to its private module ([#880](https://github.com/vymalo/another-adam-rs/issues/880)) ([d4480d8](https://github.com/vymalo/another-adam-rs/commit/d4480d85fcd2e9c0e96038b3662d45cdea8b1c61))


### Tests

* **coder:** keep the no-npm step of run-pods clear of shellcheck ([#877](https://github.com/vymalo/another-adam-rs/issues/877)) ([af21a2c](https://github.com/vymalo/another-adam-rs/commit/af21a2cfba2465b57f1c12294a8a194294357c57))


### Build System

* **coder:** move the workspace base to 1.100.0-ff349ed ([#876](https://github.com/vymalo/another-adam-rs/issues/876)) ([32e54bc](https://github.com/vymalo/another-adam-rs/commit/32e54bc755bc003b9c6fe035ca2b01b09792583a))

## [0.26.0](https://github.com/vymalo/another-adam-rs/compare/v0.25.0...v0.26.0) (2026-12-08)


### Features

* **session:** send a message to another session of the person (C11) ([#863](https://github.com/vymalo/another-adam-rs/issues/863)) ([22c7453](https://github.com/vymalo/another-adam-rs/commit/22c74531273c936796840379f7ce462886b433e7))
* **usage:** the call report carries the model response's id ([#871](https://github.com/vymalo/another-adam-rs/issues/871)) ([2bb3e2f](https://github.com/vymalo/another-adam-rs/commit/2bb3e2f327a237fb9c3f677777810a27dc2a4f08))


### Bug Fixes

* **deps:** bump serde_json past two 2026 advisories (RUSTSEC-2026-0649, -0650) ([#864](https://github.com/vymalo/another-adam-rs/issues/864)) ([2513336](https://github.com/vymalo/another-adam-rs/commit/251333614c49d850109c36ecf0a3a56c2b005cb4))
* **deps:** serde_json 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650 ([#868](https://github.com/vymalo/another-adam-rs/issues/868)) ([3101c52](https://github.com/vymalo/another-adam-rs/commit/3101c52e7f428b547a596f3c5796200adcb10619))
* **image:** coder builds its GitHub MCP server on Go 1.27.4 and upgrades Debian packages, clears the fixable Debian and Go findings ([#869](https://github.com/vymalo/another-adam-rs/issues/869)) ([49bfc85](https://github.com/vymalo/another-adam-rs/commit/49bfc8523b28822397ba2aabcf80c22604fe13b5))
* **session-link:** remember an id only after the receiver acked it ([#866](https://github.com/vymalo/another-adam-rs/issues/866)) ([43a5f2a](https://github.com/vymalo/another-adam-rs/commit/43a5f2a2b915c4ce5eab7c35ab6e3f7c867f3a6a))


### Build System

* **coder:** move the workspace base to 1.100.0-1fe0b7d ([#870](https://github.com/vymalo/another-adam-rs/issues/870)) ([ebad62d](https://github.com/vymalo/another-adam-rs/commit/ebad62da592d9631a34243cef51137da9e35710e))


### Continuous Integration

* **image:** scan the coder and agent images with Trivy before they ship ([#867](https://github.com/vymalo/another-adam-rs/issues/867)) ([0209ccf](https://github.com/vymalo/another-adam-rs/commit/0209ccfc1dad6d2169755c601924c6244ae4c7cf))


### Chores

* **deploy:** bump coder to sha-22c7453 ([27fc165](https://github.com/vymalo/another-adam-rs/commit/27fc165bffccd57fe25aa5a0dcd6fe99eaf36a56))
* **deploy:** bump coder to sha-2513336 ([b985adb](https://github.com/vymalo/another-adam-rs/commit/b985adba1401d113ff93692acc863c2bea31fdcd))
* **deploy:** bump coder to sha-4150be4 ([e9cd770](https://github.com/vymalo/another-adam-rs/commit/e9cd7707ba78df3098715b8df7d3fb0dd72ea859))
* **deploy:** bump coder to sha-43a5f2a ([27ce18e](https://github.com/vymalo/another-adam-rs/commit/27ce18e46a9cdca568dbd06aaa62182019c68591))
* **deploy:** bump coder to sha-49bfc85 ([dff4db6](https://github.com/vymalo/another-adam-rs/commit/dff4db666b45c328677ed1f6549bce2181027381))
* **deploy:** bump coder to sha-5150168 ([7cec641](https://github.com/vymalo/another-adam-rs/commit/7cec6410ef5125855e2ba5fdc8f5da95fd69b3ab))
* **deploy:** bump coder to sha-82e2a87 ([01b1cf3](https://github.com/vymalo/another-adam-rs/commit/01b1cf3f5a3792e45c903aff3660deb0b6034aee))

## [0.25.0](https://github.com/vymalo/another-adam-rs/compare/v0.24.0...v0.25.0) (2026-12-07)


### Features

* **engine:** typed questions/v1 set and answers for hosts ([#861](https://github.com/vymalo/another-adam-rs/issues/861)) ([5150168](https://github.com/vymalo/another-adam-rs/commit/5150168d70fffa3719e2bd3f5ff1d4f31e1a7288))
* **session-link:** the SessionLink port, its types, the in-process adapter and the testkit (ANR-1721) ([#860](https://github.com/vymalo/another-adam-rs/issues/860)) ([4150be4](https://github.com/vymalo/another-adam-rs/commit/4150be492c9d32a3f47d727f3c244434ce948c1f))


### Chores

* **deploy:** bump coder to sha-9a78e28 ([19eec98](https://github.com/vymalo/another-adam-rs/commit/19eec9864473fffc5ccdcce5cd777e439eed7f64))
* **deploy:** bump coder to sha-cd4ea32 ([fcdbe57](https://github.com/vymalo/another-adam-rs/commit/fcdbe57b65d86bea0349c35fac0c47e257a45a10))

## [0.24.0](https://github.com/vymalo/another-adam-rs/compare/v0.23.1...v0.24.0) (2026-12-07)


### ⚠ BREAKING CHANGES

* **ui:** the ask_user tool is removed with no dormant path. Agents and clients ask and answer with `questions` and the questions/v1 data parts; a parked run that waits on an A2UI form of an earlier build is not answered by a form action any more.

### Features

* **otel:** the store's pool numbers as instruments, labelled by a typed pool set (ANR-1536) ([#853](https://github.com/vymalo/another-adam-rs/issues/853)) ([356ddd5](https://github.com/vymalo/another-adam-rs/commit/356ddd58ad5a093bf4b003fde8b9fc016f554ebe))
* **questions:** the adam-questions crate, the types and checks of a step-by-step question set ([#852](https://github.com/vymalo/another-adam-rs/issues/852)) ([387e233](https://github.com/vymalo/another-adam-rs/commit/387e233d086e6f9d04215dfeb1d639ee00d3b0b9))
* **sessions:** a session's reasoningEffort, sent and refused against the alias's levels (ANR-1529) ([#855](https://github.com/vymalo/another-adam-rs/issues/855)) ([42b1f2a](https://github.com/vymalo/another-adam-rs/commit/42b1f2a01a623107be1a19be3a50c7f1fa516822))
* **sessions:** a session's temperature, within the range its alias declares (ANR-1530) ([#859](https://github.com/vymalo/another-adam-rs/issues/859)) ([b58c22f](https://github.com/vymalo/another-adam-rs/commit/b58c22feb7c4d890cb58fee6d4eb258ae9553645))
* **ui:** the questions tool asks a step-by-step set, and ask_user is gone ([#858](https://github.com/vymalo/another-adam-rs/issues/858)) ([9a78e28](https://github.com/vymalo/another-adam-rs/commit/9a78e2853b7c6e9023b65f8cffa9a84b95fa49c6))


### Documentation

* **reference:** the wire, standard for every caller and signed for first-party callers ([#857](https://github.com/vymalo/another-adam-rs/issues/857)) ([95a9ccd](https://github.com/vymalo/another-adam-rs/commit/95a9ccd7ea85e7ea7523d22c95f611a83cd2f393))


### Build System

* move Node to 26 ([#856](https://github.com/vymalo/another-adam-rs/issues/856)) ([82a638f](https://github.com/vymalo/another-adam-rs/commit/82a638fed580fc8c07e59a7b60fa2b2b7d441296))


### Chores

* **deploy:** bump coder to sha-356ddd5 ([04ab032](https://github.com/vymalo/another-adam-rs/commit/04ab032e366612edd43d7d2f7275911f30c4c3cd))
* **deploy:** bump coder to sha-387e233 ([8345065](https://github.com/vymalo/another-adam-rs/commit/8345065f969b0c519486fd249d4d66ccfe38533e))
* **deploy:** bump coder to sha-41ae16c ([4307c51](https://github.com/vymalo/another-adam-rs/commit/4307c5176bc28c20c0eb08fd761f19f92426ded8))
* **deploy:** bump coder to sha-526a386 ([885b220](https://github.com/vymalo/another-adam-rs/commit/885b2200f36c51dd95fdada8ad535a699b8dd237))
* **deploy:** bump coder to sha-82a638f ([1727de7](https://github.com/vymalo/another-adam-rs/commit/1727de7bbbe1696d124bfbc712e87ef4f4a3c7d7))

## [0.23.1](https://github.com/vymalo/another-adam-rs/compare/v0.23.0...v0.23.1) (2026-12-06)


### Tests

* **engine:** a file of a Say reaches the model as a file part named by its id ([#850](https://github.com/vymalo/another-adam-rs/issues/850)) ([526a386](https://github.com/vymalo/another-adam-rs/commit/526a3866f507d38132ebd9dcabb015c3e65373c9))


### Chores

* **deploy:** bump coder to sha-f1cfc77 ([f4d8dab](https://github.com/vymalo/another-adam-rs/commit/f4d8daba8f9c7d7e39bd3ae93882e359bd562587))

## [0.23.0](https://github.com/vymalo/another-adam-rs/compare/v0.22.0...v0.23.0) (2026-12-06)


### Features

* **a2a:** read a file reference as a file part and list file-refs/v1 on the card ([#848](https://github.com/vymalo/another-adam-rs/issues/848)) ([09ad14d](https://github.com/vymalo/another-adam-rs/commit/09ad14db65c85af9cfd1967f0a0880828bc68307))

## [0.22.0](https://github.com/vymalo/another-adam-rs/compare/v0.21.0...v0.22.0) (2026-12-06)


### Features

* **a2a-runtime:** write a data part as a marked line, not raw JSON ([#845](https://github.com/vymalo/another-adam-rs/issues/845)) ([afe650b](https://github.com/vymalo/another-adam-rs/commit/afe650be39af9371c9d2483a367beb7e2294311d))
* **a2a:** keep the thread the person's binding names beside the prompt source ([#841](https://github.com/vymalo/another-adam-rs/issues/841)) ([fe19792](https://github.com/vymalo/another-adam-rs/commit/fe19792cd992f1cfdf3fce190e97d9787144b661))
* **adam-a2a:** CompactTransport, the SDK client's Transport over the compact signed wire (W4, part 1) ([#839](https://github.com/vymalo/another-adam-rs/issues/839)) ([efb3a89](https://github.com/vymalo/another-adam-rs/commit/efb3a8914cf7abd3546512a252dbadb249fc99f0))
* **adam-a2a:** features signed and standard, so a build holds either binding or both ([#837](https://github.com/vymalo/another-adam-rs/issues/837)) ([6e5bd5f](https://github.com/vymalo/another-adam-rs/commit/6e5bd5ff8638cb7841b9184a8f153995a68a2fed))
* **adam-model:** the prompt pair keeps what its binding covers, so a run can pass the person's envelope on (W4, part 2a) ([#840](https://github.com/vymalo/another-adam-rs/issues/840)) ([bbd5e28](https://github.com/vymalo/another-adam-rs/commit/bbd5e287629e7a57f8f52ebcf7b40d8ba75b6aac))
* **assembly:** call a remote subagent on the compact wire and pass the person's envelope on ([#842](https://github.com/vymalo/another-adam-rs/issues/842)) ([841f3b4](https://github.com/vymalo/another-adam-rs/commit/841f3b4c5678e662a5742a719619f2eb32845545))
* **engine:** let a Say carry data parts and file ids ([#846](https://github.com/vymalo/another-adam-rs/issues/846)) ([87d43a6](https://github.com/vymalo/another-adam-rs/commit/87d43a6179834cca2ee260bbb8db97862a11a2fb))
* **model:** name a file by id in a message, and write it on the Responses wire ([#847](https://github.com/vymalo/another-adam-rs/issues/847)) ([8b7060a](https://github.com/vymalo/another-adam-rs/commit/8b7060a3747c51157aa5b93bd9b3be979ee2b730))


### Bug Fixes

* **assembly:** never call an agent that lists the compact wire on a standard binding ([#843](https://github.com/vymalo/another-adam-rs/issues/843)) ([fca2e71](https://github.com/vymalo/another-adam-rs/commit/fca2e71a7ae5249280d0ab9d46345800569bebbd))
* **model-responses:** do not chain to a response the provider did not store ([#844](https://github.com/vymalo/another-adam-rs/issues/844)) ([b9076ff](https://github.com/vymalo/another-adam-rs/commit/b9076ff32e765f9070855ef64c7da624d15fa409))


### Tests

* the binary tests use A2A_BINDINGS=standard, and the serve test expects the docs off by default ([#831](https://github.com/vymalo/another-adam-rs/issues/831)) ([915f44c](https://github.com/vymalo/another-adam-rs/commit/915f44cd65afce5ce2f04872facc6936f77478d9))


### Chores

* **deploy:** bump coder to sha-095249d ([2231e13](https://github.com/vymalo/another-adam-rs/commit/2231e13ab19dcdf9269f2b46d77b990592e20a23))
* **deploy:** bump coder to sha-6e5bd5f ([b69cdd4](https://github.com/vymalo/another-adam-rs/commit/b69cdd4afedcdc343f3237869d21f5332f2abcac))
* **deploy:** bump coder to sha-b9076ff ([4a803f1](https://github.com/vymalo/another-adam-rs/commit/4a803f146c86d517f628f6722b27d6ac96c3330a))
* **deploy:** bump coder to sha-f3bcfc7 ([40f8b30](https://github.com/vymalo/another-adam-rs/commit/40f8b3076def80dfe50a6d1f647783840cf3343d))
* **deploy:** bump coder to sha-fca2e71 ([eecd670](https://github.com/vymalo/another-adam-rs/commit/eecd670774a75b1788c9805fd6fa8ed3a002c1a8))

## [0.21.0](https://github.com/vymalo/another-adam-rs/compare/v0.20.0...v0.21.0) (2026-12-06)


### Features

* **usage:** keep the gateway's billing_id and report it as billingId ([#835](https://github.com/vymalo/another-adam-rs/issues/835)) ([f3bcfc7](https://github.com/vymalo/another-adam-rs/commit/f3bcfc7e43703c20bb96837f67c1a45f84a63c1b))

## [0.20.0](https://github.com/vymalo/another-adam-rs/compare/v0.19.1...v0.20.0) (2026-12-06)


### ⚠ BREAKING CHANGES

* **adam-service:** A2A_STANDARD is gone (set A2A_BINDINGS=standard), and VERIFY_REDIS_URL alone no longer serves /rpc (add `signed`).

### Features

* **adam-a2a:** the card lists exactly the interfaces the server serves, the compact /rpc one included ([#833](https://github.com/vymalo/another-adam-rs/issues/833)) ([a817b76](https://github.com/vymalo/another-adam-rs/commit/a817b7695c7f061100a83b7ab71ba01f6fa4dd28))
* **adam-service:** A2A_BINDINGS replaces A2A_STANDARD, the signed API and the standard bindings chosen one by one ([#834](https://github.com/vymalo/another-adam-rs/issues/834)) ([07fa710](https://github.com/vymalo/another-adam-rs/commit/07fa710cab858fba5e9ba534248ed34ef8bcafad))


### Bug Fixes

* unbreak main's docs site and embedded jobs (RequestSigner links, share_text gate) ([#829](https://github.com/vymalo/another-adam-rs/issues/829)) ([2abb071](https://github.com/vymalo/another-adam-rs/commit/2abb0716a88c75e09705e279bbb8de1ccb24ddb7))


### Chores

* **deploy:** bump coder to sha-efd7ec6 ([96e0544](https://github.com/vymalo/another-adam-rs/commit/96e0544d9cb4f7516e277f4ac45e41dcca184359))
* **deploy:** bump coder to sha-f5b1844 ([8f87504](https://github.com/vymalo/another-adam-rs/commit/8f87504ab54bd5a67ddac2648a5574b6f2657ffc))

## [0.19.1](https://github.com/vymalo/another-adam-rs/compare/v0.19.0...v0.19.1) (2026-12-06)


### Bug Fixes

* **adam-service:** install a rustls crypto provider before the check of calls connects to Redis ([#827](https://github.com/vymalo/another-adam-rs/issues/827)) ([b0f0556](https://github.com/vymalo/another-adam-rs/commit/b0f0556d546ca038a326a3bf4293ef57604cee91))

## [0.19.0](https://github.com/vymalo/another-adam-rs/compare/v0.18.0...v0.19.0) (2026-12-06)


### Features

* **adam-mcp:** sign every request of an HTTP connection with the agent's own signer (W5, part 1) ([#825](https://github.com/vymalo/another-adam-rs/issues/825)) ([efd7ec6](https://github.com/vymalo/another-adam-rs/commit/efd7ec689b77e99d0352d3f803208b697e497e15))
* **adam-service:** the process's leaf signs its requests to the thread tools (W5, part 2) ([#826](https://github.com/vymalo/another-adam-rs/issues/826)) ([407ae2d](https://github.com/vymalo/another-adam-rs/commit/407ae2d1be4181c1dbd3d0409f9ab85eae630c54))
* **deploy:** mount a CA ConfigMap for the MCP servers and set MCP_CA_FILE ([#823](https://github.com/vymalo/another-adam-rs/issues/823)) ([b6e8afd](https://github.com/vymalo/another-adam-rs/commit/b6e8afd366fa80e9d417509c254f2e98a1ab12be))


### Chores

* **deploy:** bump coder to sha-8598155 ([1c9fe86](https://github.com/vymalo/another-adam-rs/commit/1c9fe86c339c26e98f4cb29f8fbdf51c949bd98f))
* **deploy:** bump coder to sha-b6e8afd ([e767c4a](https://github.com/vymalo/another-adam-rs/commit/e767c4af7995a956ba3af0b11e64b66b552d469d))
* **deploy:** bump coder to sha-d1e942e ([f541f28](https://github.com/vymalo/another-adam-rs/commit/f541f28e6d491553403ecb6359a9da037c2cf432))

## [0.18.0](https://github.com/vymalo/another-adam-rs/compare/v0.17.0...v0.18.0) (2026-12-06)


### ⚠ BREAKING CHANGES

* **adam-a2a:** the standard A2A bindings are an opt-in, the legacy aliases are removed, and the docs are off by default (ADR 0108 W3) ([#810](https://github.com/vymalo/another-adam-rs/issues/810))
* **adam-a2a:** /rpc takes the compact signed wire only, and the user comes from the orchestrator's stamp or the person's envelope (ADR 0108 W2, ADR 0110) ([#809](https://github.com/vymalo/another-adam-rs/issues/809))

### Features

* **a2a:** schedules/v1, a caller's own schedules whose firings are the caller's tasks ([#820](https://github.com/vymalo/another-adam-rs/issues/820)) ([85b1b9e](https://github.com/vymalo/another-adam-rs/commit/85b1b9e257c2eeb6d394d150ae444b12b30afb89))
* **adam-a2a:** /rpc takes the compact signed wire only, and the user comes from the orchestrator's stamp or the person's envelope (ADR 0108 W2, ADR 0110) ([#809](https://github.com/vymalo/another-adam-rs/issues/809)) ([ccc2d9e](https://github.com/vymalo/another-adam-rs/commit/ccc2d9ecc93e60e73b1be56b706105cb24cdb550))
* **adam-a2a:** the standard A2A bindings are an opt-in, the legacy aliases are removed, and the docs are off by default (ADR 0108 W3) ([#810](https://github.com/vymalo/another-adam-rs/issues/810)) ([dcb32fa](https://github.com/vymalo/another-adam-rs/commit/dcb32fa23cdbd9986f1bb4b59cf075cf97782681))
* **adam-agent:** the chat profile and the engine keep to the access tier, with a cap ([#819](https://github.com/vymalo/another-adam-rs/issues/819)) ([efa693d](https://github.com/vymalo/another-adam-rs/commit/efa693d0d5eee3ad46af07f1ecc05ed11ed9b69e))
* **adam-engine:** run remote (a2a:) subagents behind the feature remote ([#813](https://github.com/vymalo/another-adam-rs/issues/813)) ([55ca6c8](https://github.com/vymalo/another-adam-rs/commit/55ca6c81f4a6800758e1831dfd44c27153a2596e))
* **engine:** run an agent's MCP servers under the host's policy ([#814](https://github.com/vymalo/another-adam-rs/issues/814)) ([60695fe](https://github.com/vymalo/another-adam-rs/commit/60695fe6096221f31e6122011f235136789cb60a)), closes [#277](https://github.com/vymalo/another-adam-rs/issues/277)
* **uploads:** folder agents and MCP files send large files by reference ([#822](https://github.com/vymalo/another-adam-rs/issues/822)) ([8598155](https://github.com/vymalo/another-adam-rs/commit/859815545038ab4db04a75002ee4c6832e392fed))


### Bug Fixes

* **adam-agent:** --version and --help answer before the profile checks ([#817](https://github.com/vymalo/another-adam-rs/issues/817)) ([222b796](https://github.com/vymalo/another-adam-rs/commit/222b796dc4a2438c04928584186c8c115246b75c))
* **adam-model-anthropic:** the thinking_budget wire keeps the extra body's other thinking members ([#330](https://github.com/vymalo/another-adam-rs/issues/330)) ([#812](https://github.com/vymalo/another-adam-rs/issues/812)) ([7171971](https://github.com/vymalo/another-adam-rs/commit/7171971f11181002508c972fb6acb95b4d57da8c))
* **tests:** the image smoke tests prove the defaults and the opted-in standard bindings (ADR 0108 W3) ([#815](https://github.com/vymalo/another-adam-rs/issues/815)) ([0fff66b](https://github.com/vymalo/another-adam-rs/commit/0fff66b069ea08ca622dcd41ba9df9c37d0925df))


### Documentation

* **how-to:** the embedded local agent is a page of its own ([#821](https://github.com/vymalo/another-adam-rs/issues/821)) ([4b0a628](https://github.com/vymalo/another-adam-rs/commit/4b0a62891afdf1654caaceee1decce3ccb51b2b3))


### Tests

* **adam-engine:** the remote-subagent test serves the standard A2A bindings ([#818](https://github.com/vymalo/another-adam-rs/issues/818)) ([b13cd01](https://github.com/vymalo/another-adam-rs/commit/b13cd018585ae50d887f39aeaf3d30a165f7145f))
* **adam-schedule,adam-a2a:** cron tests start at half past the hour; a large body waits for 100 Continue ([#816](https://github.com/vymalo/another-adam-rs/issues/816)) ([c9a4b5f](https://github.com/vymalo/another-adam-rs/commit/c9a4b5fdca0ea6e4f9a223ffe05b2d75e043d98f))


### Chores

* **deploy:** bump coder to sha-c600748 ([a33db17](https://github.com/vymalo/another-adam-rs/commit/a33db17f5147342a549a7307cc24c0dd291f82ee))
* **deploy:** bump coder to sha-ccc2d9e ([e7c2578](https://github.com/vymalo/another-adam-rs/commit/e7c25785ea760a8b8ed202b8b8739db40cafb5e7))

## [0.17.0](https://github.com/vymalo/another-adam-rs/compare/v0.16.0...v0.17.0) (2026-12-05)


### ⚠ BREAKING CHANGES

* **adam-service:** every profile holds its own leaf in memory and signs its model calls with it (ADR 0109) ([#805](https://github.com/vymalo/another-adam-rs/issues/805))
* **adam-agent:** the `adam-coder` binary no longer exists. Run `adam-agent` with `ADAM_PROFILE=coder`. Settings of the coder are exit 78 under the `chat` profile and the reverse.
* **memory:** Evidence gains a required method, forget, so an implementer outside this repository must add it.
* **memory:** PromotionSettings::unbuilt is removed, and adam_coder::serve no longer refuses MEMORY_PROMOTION.
* **memory:** SiMemory and Memory each gain a required method, forget, so an implementer outside this repository must add it.

### Features

* **adam-a2a:** the A2A methods as CrateStack procedures on /rpc, a generated client and a signing transport (ADR 0108, W1) ([#808](https://github.com/vymalo/another-adam-rs/issues/808)) ([fe6c2fc](https://github.com/vymalo/another-adam-rs/commit/fe6c2fc1c38c8c8ea556f30b6c9b61e12aaa79e9))
* **adam-agent:** one binary with profiles, adam-coder merges in as ADAM_PROFILE=coder (ADR 0109) ([#802](https://github.com/vymalo/another-adam-rs/issues/802)) ([03723bf](https://github.com/vymalo/another-adam-rs/commit/03723bf0049641b7935258d7563ae4adccbe7833))
* **adam-mcp:** trust a private CA for MCP servers and the thread tools (MCP_CA_FILE) ([#804](https://github.com/vymalo/another-adam-rs/issues/804)) ([a2f5c7f](https://github.com/vymalo/another-adam-rs/commit/a2f5c7ff670bcae4cf597716edbd16a8d362df5f))
* **adam-service:** every profile holds its own leaf in memory and signs its model calls with it (ADR 0109) ([#805](https://github.com/vymalo/another-adam-rs/issues/805)) ([791bf94](https://github.com/vymalo/another-adam-rs/commit/791bf9420ef384212e9c4124c60d6324eceb0175))
* **memory:** durable evidence adapters for PostgreSQL, MongoDB and Redis ([#793](https://github.com/vymalo/another-adam-rs/issues/793)) ([d1f70d9](https://github.com/vymalo/another-adam-rs/commit/d1f70d9f68f58ddaf69d923816a8e26593ea47fc))
* **memory:** forget an L1 problem or an L2 lesson through the port ([#788](https://github.com/vymalo/another-adam-rs/issues/788)) ([f8e0246](https://github.com/vymalo/another-adam-rs/commit/f8e024669bb95a3508a4ac18bde298f7dc0fb231))
* **memory:** forgetting leaves a tombstone, so a forgotten lesson is not promoted again ([#794](https://github.com/vymalo/another-adam-rs/issues/794)) ([7549ac1](https://github.com/vymalo/another-adam-rs/commit/7549ac16d3663370862d2ec7f7df6933ebf13e1d))
* **memory:** L1 is on by default for adam-agent and adam-coder ([#787](https://github.com/vymalo/another-adam-rs/issues/787)) ([a662ef8](https://github.com/vymalo/another-adam-rs/commit/a662ef878b24aee0e9a8177847b2694015c57207))
* **memory:** the promotion pass files its evidence in the store MEMORY_URL names ([#801](https://github.com/vymalo/another-adam-rs/issues/801)) ([6a0baa8](https://github.com/vymalo/another-adam-rs/commit/6a0baa8b8ab9cca09602aa7d0937e3a24fb755dd))
* **memory:** wire the promotion pass into adam-agent and adam-coder, off by default ([#790](https://github.com/vymalo/another-adam-rs/issues/790)) ([cb6ac33](https://github.com/vymalo/another-adam-rs/commit/cb6ac3360484c9b62ec96dfb7b1b594b6810b8bc))


### Bug Fixes

* **adam-runtime:** an agent's own failure keeps its findings, and the refusal goldens are cut as errors now are ([#807](https://github.com/vymalo/another-adam-rs/issues/807)) ([8c1ed7c](https://github.com/vymalo/another-adam-rs/commit/8c1ed7c4a98042a22a683572e12e5774f7cc0187))
* **adam-store-mongodb:** sweep only the blobs that may be orphans, and fence commits against the sweep ([#806](https://github.com/vymalo/another-adam-rs/issues/806)) ([75e05fd](https://github.com/vymalo/another-adam-rs/commit/75e05fda359df1dbc537e1ba5e71f657f963eb1b))
* **docker:** leave WORKSPACE_ROOT out of the image environment; regenerate the config schemas ([#803](https://github.com/vymalo/another-adam-rs/issues/803)) ([8f53942](https://github.com/vymalo/another-adam-rs/commit/8f53942eef53fa2242fc23384af6c7f8ac51be69))
* **memory:** the shipped chat example keeps no memory, and the binary tests expect L1 on elsewhere ([#799](https://github.com/vymalo/another-adam-rs/issues/799)) ([6c80983](https://github.com/vymalo/another-adam-rs/commit/6c80983e85a6006d44c6351224fc0299a6014f97))
* **store-mongodb:** read digests, not references, in the blob sweep; deep gets an hour ([#798](https://github.com/vymalo/another-adam-rs/issues/798)) ([c3f0b71](https://github.com/vymalo/another-adam-rs/commit/c3f0b712327119d3b38f535f3ebd0709f54edda7))


### Documentation

* **roadmap:** name the open question of which L1 problems the promotion pass reads ([#796](https://github.com/vymalo/another-adam-rs/issues/796)) ([44fbe64](https://github.com/vymalo/another-adam-rs/commit/44fbe64e0d047aa14028012a46546cedf5f747a1))


### Tests

* **compose:** carry the scratch project's name in the mock's response ids ([#800](https://github.com/vymalo/another-adam-rs/issues/800)) ([2f97fd9](https://github.com/vymalo/another-adam-rs/commit/2f97fd98cb8b19cc40dac44e188917e45917cfba))
* fix three stale tests that have kept main red, and cover a 429 on a chained call ([#797](https://github.com/vymalo/another-adam-rs/issues/797)) ([a015f2e](https://github.com/vymalo/another-adam-rs/commit/a015f2e22addba7327fed17ba961e7f2742cfa69))
* **store-mongodb:** run the forget and empty-audience cases against MongoDB ([#792](https://github.com/vymalo/another-adam-rs/issues/792)) ([ce7d695](https://github.com/vymalo/another-adam-rs/commit/ce7d695d7b08e4d572f9574d0a7de9ae94977efe))
* **store-sqlite:** spike the local code index's FTS5 on the bundled SQLite ([#791](https://github.com/vymalo/another-adam-rs/issues/791)) ([7666106](https://github.com/vymalo/another-adam-rs/commit/76661067851eec720d2dc738ad69e536a4b98a33))


### Chores

* **deploy:** bump coder to sha-6a0baa8 ([102b041](https://github.com/vymalo/another-adam-rs/commit/102b0415b3724acd82cb30eb7799687d0eef3efc))
* **deploy:** bump coder to sha-6c80983 ([7f52f67](https://github.com/vymalo/another-adam-rs/commit/7f52f6726a5b431a319372683186aea3095201ad))
* **deploy:** bump coder to sha-75e05fd ([4bf9726](https://github.com/vymalo/another-adam-rs/commit/4bf972645ef926aec4b659963cdc269f37f8e7d2))
* **deploy:** bump coder to sha-791bf94 ([0f3e170](https://github.com/vymalo/another-adam-rs/commit/0f3e170fdc7437dc682d14bbdeabb22f919904ab))
* **deploy:** bump coder to sha-807a045 ([5c3824f](https://github.com/vymalo/another-adam-rs/commit/5c3824f7408a892beb1dd2ebc45082f029938844))
* **deploy:** bump coder to sha-8f53942 ([0b4851d](https://github.com/vymalo/another-adam-rs/commit/0b4851d46486409bc3c9bcf9c1d110e80ca5863f))
* **deploy:** bump coder to sha-a2f5c7f ([27835d7](https://github.com/vymalo/another-adam-rs/commit/27835d748b6ac6946c37e9722a6b3ec8f27153ed))
* **deploy:** bump coder to sha-a662ef8 ([3ad8897](https://github.com/vymalo/another-adam-rs/commit/3ad8897970660129b3aa3fc62b5b98d7384a62cb))
* **deploy:** bump coder to sha-c3f0b71 ([b5b3f4a](https://github.com/vymalo/another-adam-rs/commit/b5b3f4a6013a23e346a627e8f5089ab32c657acf))
* **deploy:** bump coder to sha-c8999f7 ([5ddbfef](https://github.com/vymalo/another-adam-rs/commit/5ddbfef3153011676260ebf6fcc5380e4b35eb80))
* **deploy:** bump coder to sha-cb6ac33 ([5f02750](https://github.com/vymalo/another-adam-rs/commit/5f02750b2ca1942a679d74627038004c36a03855))
* **deploy:** bump coder to sha-d1f70d9 ([b210923](https://github.com/vymalo/another-adam-rs/commit/b210923c202814501c96ca5b70cc34ea4c399d90))

## [0.16.0](https://github.com/vymalo/another-adam-rs/compare/v0.15.0...v0.16.0) (2026-12-05)


### ⚠ BREAKING CHANGES

* **model-responses:** ProviderTurn has a new public field, response, so a struct literal needs it. Interactive Responses requests carry store: true instead of

### Features

* **model-responses:** chain every interactive Responses call with previous_response_id ([#785](https://github.com/vymalo/another-adam-rs/issues/785)) ([c8999f7](https://github.com/vymalo/another-adam-rs/commit/c8999f791a6a89ab20e93901e7161667aa319b5b))


### Chores

* **deploy:** bump coder to sha-b6001b2 ([194150e](https://github.com/vymalo/another-adam-rs/commit/194150e6242c9a2a5c52d838dac5c9dac758d9b9))

## [0.15.0](https://github.com/vymalo/another-adam-rs/compare/v0.14.0...v0.15.0) (2026-12-03)


### ⚠ BREAKING CHANGES

* **model:** provider offers for DeepInfra, OpenRouter and Together, MODEL_PROVIDER (ADR 0098 D6) ([#775](https://github.com/vymalo/another-adam-rs/issues/775))
* **model:** prompt-statement/v1 entries use {user, binding}; adam_model::PromptStatement::new takes (user, binding); signing settings, the signing feature, the coder-signed image and run-signer no longer exist.

### Features

* **bench:** cache hit rate and cost per wire, and the wire is the config's (ADR 0097 W7) ([#778](https://github.com/vymalo/another-adam-rs/issues/778)) ([61c2944](https://github.com/vymalo/another-adam-rs/commit/61c2944892616473e8fddafaba960fe57f3f6427))
* **deploy:** chart values for the urgency settings (ADR 0098) ([#777](https://github.com/vymalo/another-adam-rs/issues/777)) ([654672a](https://github.com/vymalo/another-adam-rs/commit/654672a1e5be583bfa4bf7259bf99b90e93a6e4b))
* **memory:** one main process per memory folder, and MongoDB keeps every retired lesson ([#780](https://github.com/vymalo/another-adam-rs/issues/780)) ([19bce49](https://github.com/vymalo/another-adam-rs/commit/19bce492951a3355e6376fc24a34b996a2e8ceda))
* **model-openai:** provider batch on the Chat Completions wire (ADR 0098) ([#781](https://github.com/vymalo/another-adam-rs/issues/781)) ([92ae8a5](https://github.com/vymalo/another-adam-rs/commit/92ae8a5635b8881bb47e46491571ed0a77da26ee))
* **model:** provider offers for DeepInfra, OpenRouter and Together, MODEL_PROVIDER (ADR 0098 D6) ([#775](https://github.com/vymalo/another-adam-rs/issues/775)) ([fcda4eb](https://github.com/vymalo/another-adam-rs/commit/fcda4ebced1cf5cc720382bea84e3f8b88d17757))
* **model:** send the person's signed prompt on every model call, retire the run signer ([#769](https://github.com/vymalo/another-adam-rs/issues/769)) ([6e22f1f](https://github.com/vymalo/another-adam-rs/commit/6e22f1fb23b8856b9bc68a278308ffa9fc13ddca))


### Bug Fixes

* **coder:** keep a run call chain under the worker stack; the coverage runtime variable in the hook test ([#774](https://github.com/vymalo/another-adam-rs/issues/774)) ([0352b4a](https://github.com/vymalo/another-adam-rs/commit/0352b4afff07c3fcc17033cd1db75707127a405a))
* **model-openai:** a streamed tool call keeps the provider's extra_content (thought_signature) ([#772](https://github.com/vymalo/another-adam-rs/issues/772)) ([d3d8fb9](https://github.com/vymalo/another-adam-rs/commit/d3d8fb97f456c02e8d17a0d506b7433044d5d7e4))
* **store:** gc_body never collects the generation the run's head names ([#773](https://github.com/vymalo/another-adam-rs/issues/773)) ([ece0746](https://github.com/vymalo/another-adam-rs/commit/ece0746fa460ca8e771c740c6a9f5af00b1e072b))


### Documentation

* **adam-otel:** say the crate exports metrics and logs as well as spans ([#771](https://github.com/vymalo/another-adam-rs/issues/771)) ([b56d8df](https://github.com/vymalo/another-adam-rs/commit/b56d8dfcfacbc633aaadd080cd5785ca3cd7dc1a))


### Tests

* **memory:** the stronger tests for Memory, SiMemory and Evidence (ADR 0095 T6) ([#776](https://github.com/vymalo/another-adam-rs/issues/776)) ([7f4007c](https://github.com/vymalo/another-adam-rs/commit/7f4007c99aa11e33d33f2f5c3f48aa0279295b57))
* **store-sqlite:** run the two one-process checks in sequence, so no fork holds the lock ([#782](https://github.com/vymalo/another-adam-rs/issues/782)) ([43a840d](https://github.com/vymalo/another-adam-rs/commit/43a840d2e09a07a1ab0f67661927d6856b833b82))
* **store:** the old race cases take Load, and the duplicates go (ADR 0095 T7) ([#779](https://github.com/vymalo/another-adam-rs/issues/779)) ([a845046](https://github.com/vymalo/another-adam-rs/commit/a8450460c6c320c64af0054b474e15ac3607e8d8))


### Chores

* **deploy:** bump coder to sha-5da3b6c ([d398bd7](https://github.com/vymalo/another-adam-rs/commit/d398bd7eca9f2729ed5a82bfed97e890238bf813))
* **deploy:** bump coder to sha-6e22f1f ([386d333](https://github.com/vymalo/another-adam-rs/commit/386d333de6638af39f5393ebf54616faef14f3ad))
* **deploy:** bump coder to sha-7f4007c ([021a59d](https://github.com/vymalo/another-adam-rs/commit/021a59dd79834a1cf3331666bfb6ab4b56ae0ddf))
* **deploy:** bump coder to sha-966e7c8 ([2cfe7d5](https://github.com/vymalo/another-adam-rs/commit/2cfe7d51ed5b46860d64a0f9f30df56437ec06a2))
* **deploy:** bump coder to sha-b56d8df ([d3a35bc](https://github.com/vymalo/another-adam-rs/commit/d3a35bc41b3877a0059d6ad01dc74ebee692882e))
* **deploy:** bump coder to sha-d3d8fb9 ([840190a](https://github.com/vymalo/another-adam-rs/commit/840190a0e5b5790c24343321d95c6a9a7fc39523))

## [0.14.0](https://github.com/vymalo/another-adam-rs/compare/v0.13.0...v0.14.0) (2026-12-03)


### ⚠ BREAKING CHANGES

* **service:** ModelConfig gains batch, service_tier and tier_budget, and adam_model::UrgencyPolicy gains job_max_wait: a struct literal needs them.
* **signing:** the image ghcr.io/vymalo/another-adam-rs/coder no longer signs model calls and exits 78 on any TURN_SIGNING_*, TURN_VERIFY_* or RUN_CERT_* setting. A deployment that signs runs ghcr.io/vymalo/another-adam-rs/coder-signed (the chart does it by itself) and sets exactly one signing source. ModelConfig::turn_keys and ModelConfig::run_cert exist only with the `signing` feature of adam-service.
* **model:** off-peak scheduling: a deferred call waits for the deployment's peak hours to end (ADR 0098 D8) ([#759](https://github.com/vymalo/another-adam-rs/issues/759))
* **model:** flex and spot service tiers; a no-capacity answer is transient (ADR 0098 D7) ([#757](https://github.com/vymalo/another-adam-rs/issues/757))

### Features

* **a2a:** usage/v1 reports each call's urgency and mechanism (ADR 0098) ([#761](https://github.com/vymalo/another-adam-rs/issues/761)) ([677692c](https://github.com/vymalo/another-adam-rs/commit/677692c1d441cf0f298bdd3edd49fb77db538a1d))
* **bench:** cost and latency per mechanism in the report (ADR 0098 D9) ([#758](https://github.com/vymalo/another-adam-rs/issues/758)) ([409ebcb](https://github.com/vymalo/another-adam-rs/commit/409ebcbb75870a88d525c8e422b97e8d8d7a9331))
* **model-responses:** mixed batches, several runs in one signed upload (ADR 0098 D11) ([#762](https://github.com/vymalo/another-adam-rs/issues/762)) ([2c5fb0b](https://github.com/vymalo/another-adam-rs/commit/2c5fb0b2cffcddbceb5c86639cf30514f192d05e))
* **model:** flex and spot service tiers; a no-capacity answer is transient (ADR 0098 D7) ([#757](https://github.com/vymalo/another-adam-rs/issues/757)) ([5255a1b](https://github.com/vymalo/another-adam-rs/commit/5255a1b2caaf49a9ffcea4cb8bf1b1b9ebe9a0f9))
* **model:** off-peak scheduling: a deferred call waits for the deployment's peak hours to end (ADR 0098 D8) ([#759](https://github.com/vymalo/another-adam-rs/issues/759)) ([7f203be](https://github.com/vymalo/another-adam-rs/commit/7f203be87f901ad105aa701a9dc606b09ed18951))
* **service:** settings for batch, service tier and a job wait cap (ADR 0098) ([#764](https://github.com/vymalo/another-adam-rs/issues/764)) ([5da3b6c](https://github.com/vymalo/another-adam-rs/commit/5da3b6c23340facadc2322b9830a0118f2f7e9aa))
* **signing:** model-call signing is a build: coder-signed image, in-process run certificates ([#765](https://github.com/vymalo/another-adam-rs/issues/765)) ([ed49cf6](https://github.com/vymalo/another-adam-rs/commit/ed49cf6e97eb635674b0a6d84061d2bb66161549))


### Bug Fixes

* **coder:** honour the wait of file_diagnostics while the server works ([#766](https://github.com/vymalo/another-adam-rs/issues/766)) ([a65e260](https://github.com/vymalo/another-adam-rs/commit/a65e2607a1c435fe3034acb4744eb91f15aa3368))


### Tests

* **store-mongodb:** the journal round-trip budget counts the run checks around the write ([#763](https://github.com/vymalo/another-adam-rs/issues/763)) ([3dc7f93](https://github.com/vymalo/another-adam-rs/commit/3dc7f93df486594d38c409aab874b2754dcd5a8d))


### Chores

* **deploy:** bump coder to sha-0c2c7de ([2acf261](https://github.com/vymalo/another-adam-rs/commit/2acf261a6e3c28855a55d6693694c37a1f8a1c75))
* **deploy:** bump coder to sha-1393a20 ([ed0b1a8](https://github.com/vymalo/another-adam-rs/commit/ed0b1a8044ba052ea1a65c6af9aee2fc1cd05cc2))
* **deploy:** bump coder to sha-5a742a7 ([14fb302](https://github.com/vymalo/another-adam-rs/commit/14fb302a74fbb209df257d788f0cc10f2bb4b197))
* **deploy:** bump coder to sha-677692c ([d535ce1](https://github.com/vymalo/another-adam-rs/commit/d535ce1e3def122e9056af25dae6250140f4ed94))

## [0.13.0](https://github.com/vymalo/another-adam-rs/compare/v0.12.0...v0.13.0) (2026-12-03)


### ⚠ BREAKING CHANGES

* **model-responses:** OpenAI Batch as a ModelJobs, one run per batch (ADR 0098 D4) ([#756](https://github.com/vymalo/another-adam-rs/issues/756))
* **model:** the urgency reaches its users: a firing defers, a folder says, a deployment caps (ADR 0098 D10) ([#754](https://github.com/vymalo/another-adam-rs/issues/754))
* **model:** model calls as provider jobs a run parks on (ADR 0098 D3) ([#752](https://github.com/vymalo/another-adam-rs/issues/752))
* **model:** OpenAI background mode on the Responses wire (ADR 0098 D2) ([#750](https://github.com/vymalo/another-adam-rs/issues/750))

### Features

* **model-anthropic:** Anthropic Message Batches as a ModelJobs adapter (ADR 0098 D5) ([#755](https://github.com/vymalo/another-adam-rs/issues/755)) ([5d2580d](https://github.com/vymalo/another-adam-rs/commit/5d2580ddd1e64f6a0d418ad8ce456328d29937dd))
* **model-responses:** OpenAI Batch as a ModelJobs, one run per batch (ADR 0098 D4) ([#756](https://github.com/vymalo/another-adam-rs/issues/756)) ([1393a20](https://github.com/vymalo/another-adam-rs/commit/1393a2059bf3dcca5572259e22b6f8c24b15460c))
* **model:** model calls as provider jobs a run parks on (ADR 0098 D3) ([#752](https://github.com/vymalo/another-adam-rs/issues/752)) ([a9ff200](https://github.com/vymalo/another-adam-rs/commit/a9ff200cc63711bdb6ecd3371f3f73389f87dbfa))
* **model:** OpenAI background mode on the Responses wire (ADR 0098 D2) ([#750](https://github.com/vymalo/another-adam-rs/issues/750)) ([a1a094e](https://github.com/vymalo/another-adam-rs/commit/a1a094e73b4f901588862f445dc3209cad3d8613))
* **model:** the urgency reaches its users: a firing defers, a folder says, a deployment caps (ADR 0098 D10) ([#754](https://github.com/vymalo/another-adam-rs/issues/754)) ([0c2c7de](https://github.com/vymalo/another-adam-rs/commit/0c2c7dea4c4696a5a1b44ad95e802614d3369d51))


### Bug Fixes

* **a2a:** point the catalogue router doc link at A2aServer::router ([#739](https://github.com/vymalo/another-adam-rs/issues/739)) ([5a96d37](https://github.com/vymalo/another-adam-rs/commit/5a96d373bbf46959509c925944617e0d8060406e))


### Documentation

* an arc42 in docs/architecture, and the long docs pages split (revamp part 3) ([#746](https://github.com/vymalo/another-adam-rs/issues/746)) ([5bdcf6c](https://github.com/vymalo/another-adam-rs/commit/5bdcf6c61371909a94882bdfcf6fddf3b87bf542))
* keep the first sections of 29 long READMEs (revamp part 2) ([#744](https://github.com/vymalo/another-adam-rs/issues/744)) ([22746f5](https://github.com/vymalo/another-adam-rs/commit/22746f5b600bfbea3c07c1fa0b312ec4d2c4ac8c))
* move the ADRs and the dated review to the context repository (revamp part 1) ([#743](https://github.com/vymalo/another-adam-rs/issues/743)) ([d825e79](https://github.com/vymalo/another-adam-rs/commit/d825e79f5c4d0424a51da044d2bb9313adff8765))
* split the pages tests read, move ADR 0048, and change the tests with them (revamp part 5) ([#751](https://github.com/vymalo/another-adam-rs/issues/751)) ([50e9d0b](https://github.com/vymalo/another-adam-rs/commit/50e9d0beb302e0dc53148047647b59689bbe3a64))
* this repository's roadmap, with the items the family roadmap named ([#747](https://github.com/vymalo/another-adam-rs/issues/747)) ([7b6788b](https://github.com/vymalo/another-adam-rs/commit/7b6788b17bec7c5a1ee7fe74c61fe193500abfe2))


### Tests

* **model:** a live probe of the Anthropic, Chat Completions and Responses wires ([#749](https://github.com/vymalo/another-adam-rs/issues/749)) ([cf728a4](https://github.com/vymalo/another-adam-rs/commit/cf728a466e2239d5c981faa13b3f487aa1b37583))
* **store:** faults on the wire and kills, and the two MongoDB bugs they found (ADR 0095 T3b) ([#753](https://github.com/vymalo/another-adam-rs/issues/753)) ([d3a07b5](https://github.com/vymalo/another-adam-rs/commit/d3a07b5747844e8f1cfc4b18e33c982714eb9a15))


### Build System

* pin the local toolchain in mise.toml ([#745](https://github.com/vymalo/another-adam-rs/issues/745)) ([78bd4ce](https://github.com/vymalo/another-adam-rs/commit/78bd4cec4c64534826b264ded8e4b013c1f15fce))
* **store-sqlite:** accept rusqlite 0.38 to 0.41 ([#741](https://github.com/vymalo/another-adam-rs/issues/741)) ([415e7b9](https://github.com/vymalo/another-adam-rs/commit/415e7b92fd9864c1dada9938ba28e8b1f64473db))


### Continuous Integration

* **tests:** a nightly deep run of the stronger tests, and MongoDB 8.0 in compose ([#748](https://github.com/vymalo/another-adam-rs/issues/748)) ([c619aba](https://github.com/vymalo/another-adam-rs/commit/c619aba05496df4080cfda8de8c895329fa2b60c))


### Chores

* **deploy:** bump coder to sha-415e7b9 ([1b32453](https://github.com/vymalo/another-adam-rs/commit/1b32453f42d2c7533e081e600c58c1461055b2d3))
* **deploy:** bump coder to sha-5a96d37 ([ba9a49e](https://github.com/vymalo/another-adam-rs/commit/ba9a49ed90d77f687be887f4e980167ffa31747c))
* **deploy:** bump coder to sha-5bdcf6c ([4c46f77](https://github.com/vymalo/another-adam-rs/commit/4c46f77ebe24b915f62a6d249ddfb978a16f66b6))
* **deploy:** bump coder to sha-78bd4ce ([2b44fa2](https://github.com/vymalo/another-adam-rs/commit/2b44fa28fa3df246d419b16facded4ffa4d17085))
* **deploy:** bump coder to sha-8081aa7 ([fd33cdc](https://github.com/vymalo/another-adam-rs/commit/fd33cdcd78de3516514bc347d027d86ef2ef2ae2))
* **deploy:** bump coder to sha-a9ff200 ([22b5f92](https://github.com/vymalo/another-adam-rs/commit/22b5f92ac4e6684c6520b055f5b957f35c2679a3))
* **deploy:** bump coder to sha-c20f27f ([081fe55](https://github.com/vymalo/another-adam-rs/commit/081fe553a3dbf3c9ce00adc5f733725ab9dca370))
* **deploy:** bump coder to sha-cf728a4 ([b4c1673](https://github.com/vymalo/another-adam-rs/commit/b4c1673d9bb1a85e076fbde218fcaae341033de3))
* **deploy:** bump coder to sha-d825e79 ([4b02a14](https://github.com/vymalo/another-adam-rs/commit/4b02a149149b7de5fcc818efe934c7b32548edee))

## [0.12.0](https://github.com/vymalo/another-adam-rs/compare/v0.11.0...v0.12.0) (2026-12-01)


### ⚠ BREAKING CHANGES

* **core:** ModelCall has path and query apart and prompt_nonce in place of prompt_jti; sign_request_at takes iat: u64 and an 8-byte nonce; body_sha256 returns the 32 bytes; VerifiedRequest changes; sign_attached, verify_attached, request_payload and TurnSignatureError::Mismatch are removed; PromptStatement::prompt_jti is replaced by prompt_nonce; MAX_PROMPT_JWS_BYTES is renamed MAX_PROMPT_SIGNATURE_BYTES; run-signer's person_and_jti is replaced by person_and_nonce.

### Features

* **a2a:** serve a public API catalogue at /.well-known/api-catalog ([#737](https://github.com/vymalo/another-adam-rs/issues/737)) ([9417aa4](https://github.com/vymalo/another-adam-rs/commit/9417aa4f9a918330366bff7fed37e72d7385ba7e))
* **core:** sign model requests as a detached COSE_Sign1 ([#734](https://github.com/vymalo/another-adam-rs/issues/734)) ([6a2650c](https://github.com/vymalo/another-adam-rs/commit/6a2650c250c25ce4c6273274e4b5fb795bfacda6)), closes [#445](https://github.com/vymalo/another-adam-rs/issues/445)


### Bug Fixes

* **a2a:** cover ServeError::Catalog and list a2a.catalog in the coder chart ([#738](https://github.com/vymalo/another-adam-rs/issues/738)) ([c20f27f](https://github.com/vymalo/another-adam-rs/commit/c20f27fbfa8d695b35485dc3930923291d4f2cd0))
* **adam-core:** accept a request signature 300 s back and 60 s ahead ([#736](https://github.com/vymalo/another-adam-rs/issues/736)) ([226958e](https://github.com/vymalo/another-adam-rs/commit/226958e46bfc3160a96a7c5a9f918f2f7cac1e1a))


### Chores

* **deploy:** bump coder to sha-226958e ([74a1926](https://github.com/vymalo/another-adam-rs/commit/74a19264b15f3105303ee11f1b295c6b70d6a6f7))
* **deploy:** bump coder to sha-6a2650c ([b4e816f](https://github.com/vymalo/another-adam-rs/commit/b4e816fe5a20948e7c705c1234c2316a3388c847))
* **deploy:** bump coder to sha-f591137 ([b55f2f9](https://github.com/vymalo/another-adam-rs/commit/b55f2f9f5720276bb36196f91dbe0148d97ec7ea))

## [0.11.0](https://github.com/vymalo/another-adam-rs/compare/v0.10.1...v0.11.0) (2026-11-30)


### ⚠ BREAKING CHANGES

* **model:** adam_service::ModelConfig gains the public field `urgency` (an UrgencyPolicy); code that builds a ModelConfig with a struct literal adds `urgency: Default::default()`. ModelError gains the variant Unsupported.

### Features

* **a2a:** the promotion/v1 extension URI, a sample delegate and one promotion pass e2e ([#725](https://github.com/vymalo/another-adam-rs/issues/725)) ([c635734](https://github.com/vymalo/another-adam-rs/commit/c635734948ad86aa13be0172b04a9fd9541f073b))
* **model:** an urgency, what a client serves, and resolve (ADR 0098 D1) ([#724](https://github.com/vymalo/another-adam-rs/issues/724)) ([c29d7d4](https://github.com/vymalo/another-adam-rs/commit/c29d7d4d61d94924e5c96293754be08613d1446f))


### Bug Fixes

* **memory:** the promotion wire reads a whole double as its count ([#726](https://github.com/vymalo/another-adam-rs/issues/726)) ([af7cee1](https://github.com/vymalo/another-adam-rs/commit/af7cee1f5ca8ab69559e4dc57f8a35e511395298))


### Tests

* **store:** the PostgreSQL performance budgets gate and its pg_stat_statements job (ADR 0095, T4) ([#731](https://github.com/vymalo/another-adam-rs/issues/731)) ([860592d](https://github.com/vymalo/another-adam-rs/commit/860592d297384959e75c01c9be7a3421ed0fcfe2))


### Chores

* **deploy:** bump coder to sha-91c3c4a ([36d8601](https://github.com/vymalo/another-adam-rs/commit/36d86013bd422ba912e93e57807c7e431bd7241b))
* **deploy:** bump coder to sha-af7cee1 ([a67542b](https://github.com/vymalo/another-adam-rs/commit/a67542b17dfc425ea153d9c20018652300c910d5))

## [0.10.1](https://github.com/vymalo/another-adam-rs/compare/v0.10.0...v0.10.1) (2026-11-30)


### Bug Fixes

* **memory:** the promotion refusal names the missing evidence store, not slice P3 ([#730](https://github.com/vymalo/another-adam-rs/issues/730)) ([a39748c](https://github.com/vymalo/another-adam-rs/commit/a39748c2105cfa5220fbcc40e9bed3901e939f57))


### Documentation

* **memory:** the promotion pass in the reference, the architecture and the chart (ADR 0096 P5) ([#729](https://github.com/vymalo/another-adam-rs/issues/729)) ([e0c1bcb](https://github.com/vymalo/another-adam-rs/commit/e0c1bcb4a8d20f5014bae58ff1dff5310f560aed))


### Tests

* **a2a-runtime:** wait for the stores' millisecond clock before creating newer runs ([#719](https://github.com/vymalo/another-adam-rs/issues/719)) ([3e482cd](https://github.com/vymalo/another-adam-rs/commit/3e482cd30d1f249c3aa864c5bea1df059a06281b))
* **deploy:** the run-pods pod check reads the sandbox socket from adam.yaml ([#720](https://github.com/vymalo/another-adam-rs/issues/720)) ([b1067ad](https://github.com/vymalo/another-adam-rs/commit/b1067add1676da6c18b633e549f1f17fbc3064d0))
* **store:** cap each skew profile at 1024 cases unless ADAM_TEST_SKEW_CASES asks ([#728](https://github.com/vymalo/another-adam-rs/issues/728)) ([9a12a13](https://github.com/vymalo/another-adam-rs/commit/9a12a135654140605871da82c34fbbcf973719ac))
* **store:** the fault sweep, clock skew and a lossy notifier (ADR 0095, T3a) ([#727](https://github.com/vymalo/another-adam-rs/issues/727)) ([73a545f](https://github.com/vymalo/another-adam-rs/commit/73a545fd452ea03c95ea25d49008e1e4ad9bbe31))


### Continuous Integration

* **tests:** run the stronger tests on main and fix/tests branches, and open an issue when main is red ([#722](https://github.com/vymalo/another-adam-rs/issues/722)) ([dbc4a7b](https://github.com/vymalo/another-adam-rs/commit/dbc4a7bbe610f9fa9972efd6fa8614e0382ccb92))


### Chores

* **deploy:** bump coder to sha-73a545f ([0ec8bd1](https://github.com/vymalo/another-adam-rs/commit/0ec8bd127871fafb9c41067d8b08785d1a5731e3))
* **deploy:** bump coder to sha-b1067ad ([c05793b](https://github.com/vymalo/another-adam-rs/commit/c05793bb4ce16d4b903849fbc2605e2860af62fb))

## [0.10.0](https://github.com/vymalo/another-adam-rs/compare/v0.9.0...v0.10.0) (2026-11-30)


### ⚠ BREAKING CHANGES

* **deploy:** render adam.yaml, the settings leave the pod's env ([#718](https://github.com/vymalo/another-adam-rs/issues/718))
* **llm-agent:** a loaded group's or a mode's words go into the history, and system stays fixed (ADR 0097 W3b) ([#714](https://github.com/vymalo/another-adam-rs/issues/714))
* **llm-agent:** a mid-run model, gateway or wire switch warns, and asks first by default (ADR 0097 W4) ([#709](https://github.com/vymalo/another-adam-rs/issues/709))

### Features

* **config:** a JSON Schema per binary, and config print and config check (ADR 0099 C3) ([#711](https://github.com/vymalo/another-adam-rs/issues/711)) ([4330fef](https://github.com/vymalo/another-adam-rs/commit/4330fef3d4642e123ee0ec66b3e8bfbe81676708))
* **deploy:** render adam.yaml, the settings leave the pod's env ([#718](https://github.com/vymalo/another-adam-rs/issues/718)) ([f733a8b](https://github.com/vymalo/another-adam-rs/commit/f733a8b97615446ab61f9fa2634d8dfdb5934214))
* **docker:** a slim agent image for adam-agent ([#713](https://github.com/vymalo/another-adam-rs/issues/713)) ([17fbb6a](https://github.com/vymalo/another-adam-rs/commit/17fbb6ae204dad14fc9232af2fab42e648cc2a04))
* **llm-agent:** a loaded group's or a mode's words go into the history, and system stays fixed (ADR 0097 W3b) ([#714](https://github.com/vymalo/another-adam-rs/issues/714)) ([4a418a8](https://github.com/vymalo/another-adam-rs/commit/4a418a800a991519736024380717de4658ae58ce))
* **llm-agent:** a mid-run model, gateway or wire switch warns, and asks first by default (ADR 0097 W4) ([#709](https://github.com/vymalo/another-adam-rs/issues/709)) ([077898e](https://github.com/vymalo/another-adam-rs/commit/077898e17c7165a2c203e3c6919289e284d2c58b))
* **memory:** the promotion pass delegated over A2A, with suggested text (ADR 0096 P3) ([#717](https://github.com/vymalo/another-adam-rs/issues/717)) ([9271cc7](https://github.com/vymalo/another-adam-rs/commit/9271cc737f0389510d8f98613a8f90768c66f9a2))
* **service:** MODEL_WIRE=anthropic selects the Anthropic Messages wire (ADR 0097) ([#707](https://github.com/vymalo/another-adam-rs/issues/707)) ([220583d](https://github.com/vymalo/another-adam-rs/commit/220583dd4a6761a3e28d5aa723e14bc4b49d56cc))


### Performance

* **model:** the history is shared behind an Arc, and for_sending copies nothing (ANR-1699) ([#712](https://github.com/vymalo/another-adam-rs/issues/712)) ([97f0f00](https://github.com/vymalo/another-adam-rs/commit/97f0f0054e88225d34dd86a8664066b5ec4981be))


### Documentation

* **config:** the docs and skills say the settings are a file (ADR 0099, C5) ([#721](https://github.com/vymalo/another-adam-rs/issues/721)) ([b5ef366](https://github.com/vymalo/another-adam-rs/commit/b5ef36602e460df3d0d881849b2712fa5c9cd74e))


### Tests

* **runtime:** advance the clock only when no look at a parked child is in flight ([#715](https://github.com/vymalo/another-adam-rs/issues/715)) ([c58c65c](https://github.com/vymalo/another-adam-rs/commit/c58c65c508986a85e8c1a46c5804a40fdf8e2eed))
* **runtime:** count the parent's reads, not the polls, in the watch-rate test ([#716](https://github.com/vymalo/another-adam-rs/issues/716)) ([9653d67](https://github.com/vymalo/another-adam-rs/commit/9653d672371db478e54d560290e49ddff996f470))
* **store-testkit:** store_races!, and two MongoDB race fixes (ADR 0095 T2) ([#708](https://github.com/vymalo/another-adam-rs/issues/708)) ([15fd161](https://github.com/vymalo/another-adam-rs/commit/15fd161bbe9350251be4cadc9f26f72b1e5ce46b))


### Chores

* **deploy:** bump coder to sha-077898e ([48c4b02](https://github.com/vymalo/another-adam-rs/commit/48c4b0268a91f4c770130b2e56e2c41a0340fea6))
* **deploy:** bump coder to sha-15fd161 ([113d6a2](https://github.com/vymalo/another-adam-rs/commit/113d6a27749ee68c67135407ae236527e11256e8))
* **deploy:** bump coder to sha-3062f84 ([4b96836](https://github.com/vymalo/another-adam-rs/commit/4b9683647861261e14b661d10afcd36f04a027b1))
* **deploy:** bump coder to sha-4330fef ([0dddb41](https://github.com/vymalo/another-adam-rs/commit/0dddb41bfdc871834e162c4705f7a1f20b05f147))
* **deploy:** bump coder to sha-6cdb565 ([79b2516](https://github.com/vymalo/another-adam-rs/commit/79b2516c3083daca38ede5f2f1abc336b18bc222))
* **deploy:** bump coder to sha-9653d67 ([15bdfa3](https://github.com/vymalo/another-adam-rs/commit/15bdfa3613ff9f7e648e451e402fbdb43dfa154a))
* **deploy:** bump coder to sha-97f0f00 ([e5a4ee3](https://github.com/vymalo/another-adam-rs/commit/e5a4ee3b1fca390f9f2742331c5ae8d0adb7d7f1))

## [0.9.0](https://github.com/vymalo/another-adam-rs/compare/v0.8.0...v0.9.0) (2026-11-29)


### ⚠ BREAKING CHANGES

* only tokio::sync, no lock, once-cell or channel of std anywhere (ADR 0101) ([#702](https://github.com/vymalo/another-adam-rs/issues/702))

### Features

* **config:** every variable of adam-coder and adam-agent is a key, read through the loader (ADR 0099 C2) ([#704](https://github.com/vymalo/another-adam-rs/issues/704)) ([1c11641](https://github.com/vymalo/another-adam-rs/commit/1c116411f27a30d334199ecf6acfadb774d10650))
* **model-anthropic:** the Anthropic Messages wire (ADR 0097 W5) ([#700](https://github.com/vymalo/another-adam-rs/issues/700)) ([74b9f36](https://github.com/vymalo/another-adam-rs/commit/74b9f3670f78dd6988545eb955255ea885a10cc7))


### Bug Fixes

* **ci:** main is green again: the bench pin moves, and the dev-stack scan reads the new docs folders ([#699](https://github.com/vymalo/another-adam-rs/issues/699)) ([e673c78](https://github.com/vymalo/another-adam-rs/commit/e673c78481f59a7482a65db7e9ee3908c7fd6563))
* **ci:** the release gate waits for coder.yml's push job, and a check holds the name ([#706](https://github.com/vymalo/another-adam-rs/issues/706)) ([6cdb565](https://github.com/vymalo/another-adam-rs/commit/6cdb5658f8253345967d8a8e0a9bbcf115bbc7c1))
* **store:** a refused commit writes nothing on SQLite and MongoDB ([#705](https://github.com/vymalo/another-adam-rs/issues/705)) ([366268c](https://github.com/vymalo/another-adam-rs/commit/366268ccfdeb52e13f96d9657073d9782e4850a7))


### Refactoring

* only tokio::sync, no lock, once-cell or channel of std anywhere (ADR 0101) ([#702](https://github.com/vymalo/another-adam-rs/issues/702)) ([60d1b7e](https://github.com/vymalo/another-adam-rs/commit/60d1b7ee43091d5445588b17ffb1d70160a39ec4))


### Documentation

* **decisions:** accept 0100 ([#697](https://github.com/vymalo/another-adam-rs/issues/697)) ([637c53e](https://github.com/vymalo/another-adam-rs/commit/637c53e4054437df785933a02bf3c7bd0b0f1ad6))


### Tests

* **store-testkit:** the reference model and store_properties! (ADR 0095 T1) ([#703](https://github.com/vymalo/another-adam-rs/issues/703)) ([a49f77a](https://github.com/vymalo/another-adam-rs/commit/a49f77aaf693d9146ff931d1afdd3d6278605696))
* the scripted mocks speak the Responses wire ([#701](https://github.com/vymalo/another-adam-rs/issues/701)) ([cafcfb0](https://github.com/vymalo/another-adam-rs/commit/cafcfb00fdb87298dd5d786301313e6de6bf3a50))


### Chores

* **deploy:** bump coder to sha-1c11641 ([ff05f8b](https://github.com/vymalo/another-adam-rs/commit/ff05f8b561fe7a153be51730975a85b294b24ca1))
* **deploy:** bump coder to sha-3c02972 ([885c2e5](https://github.com/vymalo/another-adam-rs/commit/885c2e513ee04e446896a835829151cb6a307999))
* **deploy:** bump coder to sha-74b9f36 ([7496fd2](https://github.com/vymalo/another-adam-rs/commit/7496fd259960e5db5a4db55f2e96ef21b432b2fd))
* **deploy:** bump coder to sha-7d096b4 ([5ce08a4](https://github.com/vymalo/another-adam-rs/commit/5ce08a41f76c3ca3f1ea458ae1e0e36fc952186b))
* **deploy:** bump coder to sha-cafcfb0 ([17035e4](https://github.com/vymalo/another-adam-rs/commit/17035e4824755c659addd8ad8f7596427de9ead5))
* **deploy:** bump coder to sha-dc1c163 ([62d37d0](https://github.com/vymalo/another-adam-rs/commit/62d37d0c469cd0f1c67c88aa43383bb91f0a80b1))

## [0.8.0](https://github.com/vymalo/another-adam-rs/compare/v0.7.0...v0.8.0) (2026-11-29)


### ⚠ BREAKING CHANGES

* **service:** the default model wire is now the Responses API (POST {MODEL_BASE_URL}/responses), no longer Chat Completions. Set MODEL_WIRE=chat to keep Chat Completions. ModelConfig has a new public field `wire`. Behind a gateway that bridges Responses to chat, set MODEL_WIRE=chat or declare the native surface in the gateway.
* **llm-agent:** the tools array of a run is fixed at its first call (ADR 0097 W3) ([#680](https://github.com/vymalo/another-adam-rs/issues/680))
* **model:** adam-model-http and adam-model-testkit, a provider turn binds its wire (ADR 0097 W0, W1) ([#670](https://github.com/vymalo/another-adam-rs/issues/670))
* **store:** RunUpdate has a new public field; a Store that destructures it or a caller that builds it by literal must name write_key (RunUpdate::new sets it).
* **memory:** every implementer of SiMemory or Memory must be async (#[async_trait]) and SiMemory::observe takes (scope, attempt, observation) with no root_cause; MemoryError::AttemptNotFound carries only the attempt id; PgMemory::connect/migrate and MongoMemory::connect are async, PgMemory::from_pool returns Self, MongoMemory takes the async Database; the conformance macros need an async factory and tokio as a dev-dependency.
* **assembly:** adam_assembly::SubagentTool and the tools named after subagents are gone; a hand-assembled host gives its agent SessionTools (or its own tool over ToolCtx::start_one_shot_session). A model or journal that calls a subagent by name gets an unknown-tool error, and an agent folder whose tools: names a subagent no longer loads.
* **deploy:** a values file that sets cache.create or cache.existingClaim renders no cache (the chart has no values.schema.json, so Helm ignores the keys). The chart no longer creates a PersistentVolumeClaim.
* **plugin:** Decision replaces Verdict, and a decision may ask for an action ([#560](https://github.com/vymalo/another-adam-rs/issues/560))

### Features

* **a2a:** the child-sessions front deletes a session and the card says what each helper takes ([#619](https://github.com/vymalo/another-adam-rs/issues/619)) ([b88c99b](https://github.com/vymalo/another-adam-rs/commit/b88c99b9a1541f948d17dbd41855b96a0b882289))
* **adam-runtime:** a run records the journal epoch it started on (ANR-961, ADR 0076 slices 1-2) ([#593](https://github.com/vymalo/another-adam-rs/issues/593)) ([5684908](https://github.com/vymalo/another-adam-rs/commit/56849085b966d1f00b839f4232d828b02f2a9d97))
* **adam-runtime:** a worker keeps a run it refused for its epoch out of its claims (ANR-963, ADR 0076 slice 3) ([#595](https://github.com/vymalo/another-adam-rs/issues/595)) ([8f071e2](https://github.com/vymalo/another-adam-rs/commit/8f071e25a9de70d9f04adcc9b5caf17c7924f6ef))
* **adam-service:** warn when a model alias cannot be an OTel label (ANR-1512) ([#607](https://github.com/vymalo/another-adam-rs/issues/607)) ([6b44f86](https://github.com/vymalo/another-adam-rs/commit/6b44f86f8590d77f3466d89e7ff4b43d27ae8330))
* **agent,coder:** MEMORY_URL takes redis:// and rediss:// (ADR 0081) ([#662](https://github.com/vymalo/another-adam-rs/issues/662)) ([aa67bf6](https://github.com/vymalo/another-adam-rs/commit/aa67bf6c1bcc5d8389256c20f7b08d76abab8287))
* **agent:** MEMORY_URL selects the L2 store and its adapter (ANR-1459) ([#589](https://github.com/vymalo/another-adam-rs/issues/589)) ([8cb80fe](https://github.com/vymalo/another-adam-rs/commit/8cb80fe4f7e5eb1171bda4632cf831b1576e539d))
* **assembly:** every tool source declares its tools (ANR-1319) ([#532](https://github.com/vymalo/another-adam-rs/issues/532)) ([b7715dc](https://github.com/vymalo/another-adam-rs/commit/b7715dcb8a7b5362a39de23aa8f0773e5059889c))
* **assembly:** no tool is named after a subagent; subagent_start starts every child (ADR 0089 C4) ([#600](https://github.com/vymalo/another-adam-rs/issues/600)) ([6ebddc2](https://github.com/vymalo/another-adam-rs/commit/6ebddc2f8964566feab193e82e7315e7287a69fb))
* **bench:** a repeats dimension, so a cell can run more than once (ANR-1516) ([#618](https://github.com/vymalo/another-adam-rs/issues/618)) ([fbd4106](https://github.com/vymalo/another-adam-rs/commit/fbd4106aa823b7c8f595765e1fa25b17e8619a21))
* **ci:** keep every workflow pin on its recorded major (ANR-1427) ([#548](https://github.com/vymalo/another-adam-rs/issues/548)) ([ecfa536](https://github.com/vymalo/another-adam-rs/commit/ecfa53616fcdf1e162078636691eea9a62f4a99e))
* **coder:** a prepared repository's lessons follow its AGENTS.md (ANR-1461) ([#612](https://github.com/vymalo/another-adam-rs/issues/612)) ([305be88](https://github.com/vymalo/another-adam-rs/commit/305be8876f208017b16a9f3259b948bcb78b2010))
* **coder:** run a call's independent checks at the same time (ANR-243) ([#526](https://github.com/vymalo/another-adam-rs/issues/526)) ([1add6ed](https://github.com/vymalo/another-adam-rs/commit/1add6ede494895a19c7f173fcaf10fe69d01b1da))
* **coder:** the coder keeps an L1 self-improvement memory, on by default (ADR 0081) ([#661](https://github.com/vymalo/another-adam-rs/issues/661)) ([72c7b8e](https://github.com/vymalo/another-adam-rs/commit/72c7b8ec9794a61e9a89f11940a4071176af8a3e))
* **coder:** the instructions teach a model to use the window tools well ([#635](https://github.com/vymalo/another-adam-rs/issues/635)) ([6ab7325](https://github.com/vymalo/another-adam-rs/commit/6ab7325877acba714b0efdfb50410f2472147297))
* **config:** the adam-config loader, an optional file under the environment (ADR 0099 C1) ([#693](https://github.com/vymalo/another-adam-rs/issues/693)) ([8226bd2](https://github.com/vymalo/another-adam-rs/commit/8226bd2ff94a6a3d5c9b7ba588b7ee8f04372493))
* **core:** the PoolStats port, its conformance testkit and the PostgreSQL adapter ([#621](https://github.com/vymalo/another-adam-rs/issues/621)) ([59c1a2d](https://github.com/vymalo/another-adam-rs/commit/59c1a2deb15a2c6db7ec1540df4f1b3038bb4194))
* **deploy:** no shared cache; run pods admit cache.allowedClaims ([#604](https://github.com/vymalo/another-adam-rs/issues/604)) ([024ba0f](https://github.com/vymalo/another-adam-rs/commit/024ba0f580a67e1a4e207c0fb3b64bf6735a1aac))
* **deploy:** the chart renders the OTel endpoint, and nothing when it is unset ([#617](https://github.com/vymalo/another-adam-rs/issues/617)) ([eb9bb7c](https://github.com/vymalo/another-adam-rs/commit/eb9bb7c0ce1605591b6bdaae5aa2fc0d4cbfeb50))
* **dev:** a ready-to-run usage/v1 and reasoning check for the ANR-75 human test ([#585](https://github.com/vymalo/another-adam-rs/issues/585)) ([8947d34](https://github.com/vymalo/another-adam-rs/commit/8947d34762de6cc3c81b7b7634e8a1ccdfbeb008))
* **engine:** a local agent over the person's directory, asking before a write (ANR-236) ([#547](https://github.com/vymalo/another-adam-rs/issues/547)) ([23cda5e](https://github.com/vymalo/another-adam-rs/commit/23cda5e23c9f3d68416751bc34a791b29ef30e9a))
* **engine:** a Say carries the access tier its message works under (ANR-77) ([#556](https://github.com/vymalo/another-adam-rs/issues/556)) ([c524257](https://github.com/vymalo/another-adam-rs/commit/c524257f00c69b8e8076e7a12cab83b172fa542c))
* **hooks:** the deployment's hook programs are wired into both binaries (ANR-1301) ([#605](https://github.com/vymalo/another-adam-rs/issues/605)) ([90a0de2](https://github.com/vymalo/another-adam-rs/commit/90a0de20102e4590024c6f907bb0b5c3992f8e91))
* **llm-agent:** the outcome observer stamps an attempt from a check's result (ADR 0081 M5) ([#687](https://github.com/vymalo/another-adam-rs/issues/687)) ([f52a44d](https://github.com/vymalo/another-adam-rs/commit/f52a44d75e0768bdf538417e2ac2ee443fc49978))
* **llm-agent:** the tools array of a run is fixed at its first call (ADR 0097 W3) ([#680](https://github.com/vymalo/another-adam-rs/issues/680)) ([3c02972](https://github.com/vymalo/another-adam-rs/commit/3c0297205b75d45fd6c36f2e495679f0d1897443))
* **memory:** the L2 evidence port, its in-process reference and evidence_conformance! (ADR 0093 S2) ([#652](https://github.com/vymalo/another-adam-rs/issues/652)) ([4fcf32d](https://github.com/vymalo/another-adam-rs/commit/4fcf32d4eacaf56e1b7220d4d27ca521de73ee7d))
* **memory:** the memory ports are async, and observe is keyed by the attempt (ADR 0093 S1) ([#639](https://github.com/vymalo/another-adam-rs/issues/639)) ([ede8da3](https://github.com/vymalo/another-adam-rs/commit/ede8da392ad8fda55e88c435a71d3ed57acad332))
* **memory:** the promotion pass is scheduled, with its settings and chart values (ADR 0096 P2) ([#695](https://github.com/vymalo/another-adam-rs/issues/695)) ([2e3c5c3](https://github.com/vymalo/another-adam-rs/commit/2e3c5c32e88e72b8bf6bf70643d771e54b288551))
* **memory:** the promotion pass port, its built-in adapter and conformance suite (ADR 0096 P1) ([#690](https://github.com/vymalo/another-adam-rs/issues/690)) ([5e895cf](https://github.com/vymalo/another-adam-rs/commit/5e895cfdd5313b377d59fd1c9290717322456834))
* **memory:** the promotion score is a pluggable strategy, the Wilson bound its default ([#665](https://github.com/vymalo/another-adam-rs/issues/665)) ([1a40e75](https://github.com/vymalo/another-adam-rs/commit/1a40e75e67b3ba7b7a0248d751657518f81cd055))
* **memory:** the pure promotion rule, its policy and promotion_conformance! (ADR 0093 S3) ([#659](https://github.com/vymalo/another-adam-rs/issues/659)) ([96da645](https://github.com/vymalo/another-adam-rs/commit/96da6457b8f2e8200f9d915cfae8c3343ce7211f))
* **memory:** the Redis adapter for the L2 memory port (ANR-1294) ([#537](https://github.com/vymalo/another-adam-rs/issues/537)) ([4a35d7a](https://github.com/vymalo/another-adam-rs/commit/4a35d7a27b15b48a671167c3a8289f5c9634f73b))
* **memory:** the Reviewer port, its closed Verdict and the test reviewers (ADR 0093 S4) ([#660](https://github.com/vymalo/another-adam-rs/issues/660)) ([f4a1e08](https://github.com/vymalo/another-adam-rs/commit/f4a1e087c436b994c5c90b2eca16ee2c7a369f59))
* **model-openai:** the thinking_budget wire keeps a thinking object's siblings (ANR-55) ([#544](https://github.com/vymalo/another-adam-rs/issues/544)) ([5696f59](https://github.com/vymalo/another-adam-rs/commit/5696f599ba8f54ad287a69ebb0691889a072cb9c))
* **model-responses:** the Responses API wire, stateless with encrypted reasoning (ADR 0097 W2) ([#674](https://github.com/vymalo/another-adam-rs/issues/674)) ([f6824bb](https://github.com/vymalo/another-adam-rs/commit/f6824bb976844ae6a93bd6146e5a61ee22282905))
* **mongodb:** the L2 Memory port over MongoDB, behind a `memory` feature (ANR-1293) ([#539](https://github.com/vymalo/another-adam-rs/issues/539)) ([00a714c](https://github.com/vymalo/another-adam-rs/commit/00a714c4d4e4515638b2d7e5420a553c46654557))
* **otel:** a gauge of the store's busy count ([#601](https://github.com/vymalo/another-adam-rs/issues/601)) ([2a6300b](https://github.com/vymalo/another-adam-rs/commit/2a6300b1b651826000df8f5c93d07d6a963d9c79))
* **otel:** a model call's tokens and latency, by direction and alias (ANR-1462) ([#598](https://github.com/vymalo/another-adam-rs/issues/598)) ([35463fb](https://github.com/vymalo/another-adam-rs/commit/35463fb7258085064b08982aa26a65a0c756d9f2))
* **otel:** logs over OTLP through an allowlist (ANR-1348) ([#566](https://github.com/vymalo/another-adam-rs/issues/566)) ([6545fd0](https://github.com/vymalo/another-adam-rs/commit/6545fd0a1f841ac3057bf0e8485a9f20e943bb32))
* **otel:** runs by state, the first instrument family (ANR-1449) ([#563](https://github.com/vymalo/another-adam-rs/issues/563)) ([b059919](https://github.com/vymalo/another-adam-rs/commit/b059919fa1ee6732342b93558210a05bfb9e0075))
* **otel:** the four binaries compose the OTel layer from one init (ANR-1412) ([#557](https://github.com/vymalo/another-adam-rs/issues/557)) ([a3a6207](https://github.com/vymalo/another-adam-rs/commit/a3a6207b4faf5cfdd62fe9cb4d6d4eb76a89821a))
* **otel:** the metrics half on the same switch, with closed label sets (ANR-1448) ([#559](https://github.com/vymalo/another-adam-rs/issues/559)) ([8d9d1f9](https://github.com/vymalo/another-adam-rs/commit/8d9d1f98fd1a80e81d45327f2b0058a1ddde03de))
* **otel:** the OTLP/HTTP foundation, off unless an endpoint is set (ANR-1350) ([#538](https://github.com/vymalo/another-adam-rs/issues/538)) ([2d87819](https://github.com/vymalo/another-adam-rs/commit/2d8781955d3ffd5ff1581e98ac659a7e528db62d))
* **otel:** the run dashboards, generated by a script and held to the emitted list (ANR-1349) ([#570](https://github.com/vymalo/another-adam-rs/issues/570)) ([f952aaa](https://github.com/vymalo/another-adam-rs/commit/f952aaa4a5bcd45ea17eb7d46c0c6ffc76f95245))
* **otel:** the store's next due time, and the takeover that has no source ([#637](https://github.com/vymalo/another-adam-rs/issues/637)) ([fa9e61e](https://github.com/vymalo/another-adam-rs/commit/fa9e61ec6b1b513c9428ab248cc7674c4f9aeb04))
* **otel:** tool latency by name, the second instrument family (ANR-1454) ([#575](https://github.com/vymalo/another-adam-rs/issues/575)) ([438bce4](https://github.com/vymalo/another-adam-rs/commit/438bce47d710331a9e8a11bdfda2e58dc75729ab))
* **plugin:** Decision replaces Verdict, and a decision may ask for an action ([#560](https://github.com/vymalo/another-adam-rs/issues/560)) ([d658157](https://github.com/vymalo/another-adam-rs/commit/d6581574f92f558b9e6d855b506805ead1a58de7))
* **postgres:** database pool settings and a transaction-mode pooler (ADR 0092) ([#627](https://github.com/vymalo/another-adam-rs/issues/627)) ([f02e7cc](https://github.com/vymalo/another-adam-rs/commit/f02e7cc32227a5aec60cd330b86f23bc3cf5b7dc))
* **run-cert:** the broker adapter of RunCertIssuer and the RUN_CERT_* configuration (ANR-1310) ([#533](https://github.com/vymalo/another-adam-rs/issues/533)) ([06d6e7c](https://github.com/vymalo/another-adam-rs/commit/06d6e7c56ec0571b315334a84f0a24d3814106a5))
* **run-cert:** the OpenBao adapter of RunCertIssuer, with RUN_CERT_ISSUER=openbao ([#613](https://github.com/vymalo/another-adam-rs/issues/613)) ([1823391](https://github.com/vymalo/another-adam-rs/commit/1823391d630fb07caad8ce5da6d034ab16d54de9))
* **run-signer:** a loopback sidecar that signs a run's model requests (ANR-1311) ([#564](https://github.com/vymalo/another-adam-rs/issues/564)) ([0ea492d](https://github.com/vymalo/another-adam-rs/commit/0ea492d1392ff2956bda7155d86699a51670a1b1))
* **runtime:** a declared shape admits a relayed server's tools (ANR-1390) ([#542](https://github.com/vymalo/another-adam-rs/issues/542)) ([31f9a16](https://github.com/vymalo/another-adam-rs/commit/31f9a166078af5a26899178961b1ef5678926e1d))
* **service:** MODEL_WIRE picks the model wire, and the default is now Responses (ADR 0097 W6) ([#685](https://github.com/vymalo/another-adam-rs/issues/685)) ([dc1c163](https://github.com/vymalo/another-adam-rs/commit/dc1c163773f32e494f066d19bea80fe620455697))
* **service:** the activity answer carries the epoch range and the open runs (ANR-1574) ([6ba5e92](https://github.com/vymalo/another-adam-rs/commit/6ba5e9216b7381108bc3c7daa7bffea5e195d964))
* **service:** the activity answer carries the epoch range and the open runs (ANR-1574) ([#655](https://github.com/vymalo/another-adam-rs/issues/655)) ([6ba5e92](https://github.com/vymalo/another-adam-rs/commit/6ba5e9216b7381108bc3c7daa7bffea5e195d964))
* **session:** a session's instructions and a narrowed skills catalog (ADR 0054 slice 7) ([#608](https://github.com/vymalo/another-adam-rs/issues/608)) ([c43a247](https://github.com/vymalo/another-adam-rs/commit/c43a247e4013ef1ff3f0acc85c3078ccce8dc81d))
* **sessions:** a session names a model alias from the set it may use (ANR-1487) ([#596](https://github.com/vymalo/another-adam-rs/issues/596)) ([8118970](https://github.com/vymalo/another-adam-rs/commit/8118970d23f721c9ada178a111816956dc1bf148))
* **sessions:** a session's model alias reaches the round's run (ANR-1488) ([#610](https://github.com/vymalo/another-adam-rs/issues/610)) ([014c837](https://github.com/vymalo/another-adam-rs/commit/014c8376208a80ca1177291cd9f3bd24f2a8c1ae))
* **sessions:** subagent_edit, a session's config changed within its bounds (ANR-216) ([#546](https://github.com/vymalo/another-adam-rs/issues/546)) ([7d9446f](https://github.com/vymalo/another-adam-rs/commit/7d9446f3c19a2533a6b56b1fbaa7c6396746bcd1))
* **si-memory:** the handle names its caller per call, and bind offers the tools (WIP) ([#549](https://github.com/vymalo/another-adam-rs/issues/549)) ([4db3dc3](https://github.com/vymalo/another-adam-rs/commit/4db3dc3e28d628724b42ebbedce12a8f3e6e5eeb))
* **store-postgres:** the PostgreSQL adapter for the L2 memory port ([#562](https://github.com/vymalo/another-adam-rs/issues/562)) ([6596b12](https://github.com/vymalo/another-adam-rs/commit/6596b124d2f23dbc7db353fd2b39e6cf25c7262d))
* **store:** sign journal entries and keep their signature in every adapter (ANR-1295) ([#603](https://github.com/vymalo/another-adam-rs/issues/603)) ([5973a9d](https://github.com/vymalo/another-adam-rs/commit/5973a9dd5d5ececd1ae8d155576efcf15a394c7e))
* **store:** thin adapters, every store operation a database procedure (ADR 0094) ([#667](https://github.com/vymalo/another-adam-rs/issues/667)) ([7aa92be](https://github.com/vymalo/another-adam-rs/commit/7aa92beba84773b71a0cab04542c7f2789300405))
* training export, model context windows, child sessions, bounded tool output, six language servers (ADRs 0087-0091) ([#487](https://github.com/vymalo/another-adam-rs/issues/487)) ([ff3babf](https://github.com/vymalo/another-adam-rs/commit/ff3babf84f9b9b806b3ecc37c540ff3827d1b8f8))
* **workspace:** a command environment is a list of hooks (ANR-160) ([#543](https://github.com/vymalo/another-adam-rs/issues/543)) ([ba92efa](https://github.com/vymalo/another-adam-rs/commit/ba92efa7f71fa660eedb332836a6bd52d6a77b22))


### Bug Fixes

* **adam-runtime:** drop the unused helper and use += in the skip-set tests (ANR-963) ([#615](https://github.com/vymalo/another-adam-rs/issues/615)) ([d0c5f32](https://github.com/vymalo/another-adam-rs/commit/d0c5f32e196fbdab28b866b2961f331d7524b1fb))
* **bench:** the resume phase names the runs its own plan makes (ANR-1576) ([9d5dc4f](https://github.com/vymalo/another-adam-rs/commit/9d5dc4f60714762437760dba72ab0129e1f9e7a0))
* **bench:** the resume phase names the runs its own plan makes (ANR-1576) ([#636](https://github.com/vymalo/another-adam-rs/issues/636)) ([9d5dc4f](https://github.com/vymalo/another-adam-rs/commit/9d5dc4f60714762437760dba72ab0129e1f9e7a0))
* **build:** the two small servers declare adam-otel directly, so the workspace parses ([#565](https://github.com/vymalo/another-adam-rs/issues/565)) ([d039821](https://github.com/vymalo/another-adam-rs/commit/d039821dde0ac45e382103929a3f6dd901017234))
* **ci:** a push to main gets its own concurrency group per commit (ANR-1360) ([#550](https://github.com/vymalo/another-adam-rs/issues/550)) ([2356e95](https://github.com/vymalo/another-adam-rs/commit/2356e953350f5a2f40e12025a9a4ca7beaa475c3))
* **ci:** release-please sees every merge, and docs-site says why it cancels (ANR-1457) ([#574](https://github.com/vymalo/another-adam-rs/issues/574)) ([9abdaa7](https://github.com/vymalo/another-adam-rs/commit/9abdaa770ba775c720155cdafef49357285f6ba7))
* **ci:** the cancel-stale-runs locals no longer shadow their env names (ANR-1645) ([#654](https://github.com/vymalo/another-adam-rs/issues/654)) ([f37ce33](https://github.com/vymalo/another-adam-rs/commit/f37ce332c8a4c86259b02c508cbcb35e8cc9f127))
* **ci:** the commit lint skips a merged pull request ([#644](https://github.com/vymalo/another-adam-rs/issues/644)) ([8414d68](https://github.com/vymalo/another-adam-rs/commit/8414d68f3eb8cac3053983d8e6a562d44a574dd6))
* **ci:** the release-tools job runs on node24 actions again (ANR-1410) ([#545](https://github.com/vymalo/another-adam-rs/issues/545)) ([2fe3b13](https://github.com/vymalo/another-adam-rs/commit/2fe3b131369a4a3eb86bc6e8dd0b7c0876fae5f6))
* **ci:** the required lint check counts a red tls-provider (ANR-1440) ([#553](https://github.com/vymalo/another-adam-rs/issues/553)) ([8517408](https://github.com/vymalo/another-adam-rs/commit/8517408dbb8e9b948b7d7713774ea9d8a28f26a3))
* **ci:** the sqlite probe's lockfile carries tokio's signal feature ([#651](https://github.com/vymalo/another-adam-rs/issues/651)) ([bec7892](https://github.com/vymalo/another-adam-rs/commit/bec7892763efcceff6e3267de2649cf1e8b84a0c))
* **ci:** three release.yml pin comments name the tag their SHA really is (ANR-1428) ([#555](https://github.com/vymalo/another-adam-rs/issues/555)) ([41afcce](https://github.com/vymalo/another-adam-rs/commit/41afccee178ed1d6adfa0cf325123ebc1d684f91))
* **clippy:** a dead test helper, an assign-op, and [#598](https://github.com/vymalo/another-adam-rs/issues/598)'s unused import (ANR-1515) ([f050c0c](https://github.com/vymalo/another-adam-rs/commit/f050c0c6213213772e3a6a56a8007aed6a52d656))
* **clippy:** a dead test helper, an assign-op, and [#598](https://github.com/vymalo/another-adam-rs/issues/598)'s unused import (ANR-1515) ([#616](https://github.com/vymalo/another-adam-rs/issues/616)) ([f050c0c](https://github.com/vymalo/another-adam-rs/commit/f050c0c6213213772e3a6a56a8007aed6a52d656))
* **coder:** a check's pass is reused only at its own epoch (ANR-247) ([#581](https://github.com/vymalo/another-adam-rs/issues/581)) ([46f86ab](https://github.com/vymalo/another-adam-rs/commit/46f86ab9acb4f7752867754137e54854f7b9fa10))
* **coder:** the instructions fit the 30,000-character gate again ([#642](https://github.com/vymalo/another-adam-rs/issues/642)) ([f2b7f84](https://github.com/vymalo/another-adam-rs/commit/f2b7f84159f340ef95ac739c3a7a759446625a87))
* **coder:** the language-server readiness tests gate on the latch, not the clock ([#592](https://github.com/vymalo/another-adam-rs/issues/592)) ([e130e97](https://github.com/vymalo/another-adam-rs/commit/e130e97a28ca9a2f3b75e41aa2c52512a3c7cb7e))
* **coder:** the tool table has a committed merge conflict, and one row too many ([#632](https://github.com/vymalo/another-adam-rs/issues/632)) ([fdf0b4f](https://github.com/vymalo/another-adam-rs/commit/fdf0b4f946c24c3a840e8667961210da1c06180c))
* **coder:** the turn-key names stay within 63 characters ([#541](https://github.com/vymalo/another-adam-rs/issues/541)) ([7a9d059](https://github.com/vymalo/another-adam-rs/commit/7a9d059f97436a346c1a4eeddccf8a4120763479))
* **engine:** the access-tier test stops shadowing its own helpers ([#568](https://github.com/vymalo/another-adam-rs/issues/568)) ([3dc7d68](https://github.com/vymalo/another-adam-rs/commit/3dc7d6853bbcee95994d2ed49f4ce416f64b0ef9))
* **engine:** the local agent's hook passes clippy -D warnings ([#584](https://github.com/vymalo/another-adam-rs/issues/584)) ([9aef807](https://github.com/vymalo/another-adam-rs/commit/9aef807db640ebc411fbc559e9b665899ae81a28))
* **hooks:** a queued event ends its line, and the tests count requests not lines (ANR-1453) ([#576](https://github.com/vymalo/another-adam-rs/issues/576)) ([d7f2be2](https://github.com/vymalo/another-adam-rs/commit/d7f2be2d78cfbe5d408ff96b7190f9f5431e90d8))
* **hooks:** the environment test asserts the whole set, and its import is used ([#535](https://github.com/vymalo/another-adam-rs/issues/535)) ([78e6689](https://github.com/vymalo/another-adam-rs/commit/78e668973396cb68dc3c4ecb76e6487d63d062f7))
* **llm-agent:** build the test's SessionConfig field by field ([#558](https://github.com/vymalo/another-adam-rs/issues/558)) ([9b20717](https://github.com/vymalo/another-adam-rs/commit/9b2071772c97deb997f15c6fa3d8a91a796376af))
* **llm-agent:** keep a group's loader with the tools of its server (ANR-1304) ([#536](https://github.com/vymalo/another-adam-rs/issues/536)) ([b4a38b2](https://github.com/vymalo/another-adam-rs/commit/b4a38b276db9fa5a95e48edf1e83e86174b9bca0))
* **llm-agent:** key an L1 attempt by its run and call, so a reused call id is not dropped ([#628](https://github.com/vymalo/another-adam-rs/issues/628)) ([2a7418a](https://github.com/vymalo/another-adam-rs/commit/2a7418a661a22e674fae82d249e1118de065ec5a))
* **llm-agent:** no `clone` on the `Copy` fields of the conversation snapshot (ANR-1697) ([#679](https://github.com/vymalo/another-adam-rs/issues/679)) ([c1b4f44](https://github.com/vymalo/another-adam-rs/commit/c1b4f44226602a7326bcaa9f80c9c8c45ad382d4))
* **llm-agent:** the call-span tests build the span inside the subscriber's scope ([#586](https://github.com/vymalo/another-adam-rs/issues/586)) ([fe2567e](https://github.com/vymalo/another-adam-rs/commit/fe2567ee74657f90dc504c07ea906f9445de1df5))
* **llm-agent:** the three remote-subagent cases serialise on the declared name they share ([#599](https://github.com/vymalo/another-adam-rs/issues/599)) ([56cff83](https://github.com/vymalo/another-adam-rs/commit/56cff8370c2e4b1213fceb7af0aa557cf5db86c3))
* **llm-agent:** two unused symbols in the tests, which clippy -D warnings rejects ([#611](https://github.com/vymalo/another-adam-rs/issues/611)) ([045d6a5](https://github.com/vymalo/another-adam-rs/commit/045d6a5d91b73f7448b4bf54443d0701a7e94943))
* **logs:** the eight interpolated messages log a static message and a field (ANR-1456) ([#569](https://github.com/vymalo/another-adam-rs/issues/569)) ([e5e0ce4](https://github.com/vymalo/another-adam-rs/commit/e5e0ce4341a13fd537dd586cac163f19c59d360a))
* **logs:** the fifteen messages a line scan cannot see, and a check that reads them (ANR-1458) ([#572](https://github.com/vymalo/another-adam-rs/issues/572)) ([2ff12e8](https://github.com/vymalo/another-adam-rs/commit/2ff12e8633e8f7fe10b5571fe6d821dd2eafffb8))
* **make:** the guard settles before after_run reads its report (ANR-1455) ([#579](https://github.com/vymalo/another-adam-rs/issues/579)) ([ccab10e](https://github.com/vymalo/another-adam-rs/commit/ccab10e2e0b90e994d96f40ff419d34daece0c57))
* **memory:** qualify the Memory::record link in the lesson rules ([#578](https://github.com/vymalo/another-adam-rs/issues/578)) ([ce478de](https://github.com/vymalo/another-adam-rs/commit/ce478de91251d352446372f45caef55ac05e0b3c))
* **mongodb:** recall and retire refuse an empty configured scope (ANR-1426) ([#552](https://github.com/vymalo/another-adam-rs/issues/552)) ([8ae65e6](https://github.com/vymalo/another-adam-rs/commit/8ae65e6e803afec992a4e434c892ff0853b51595))
* **otel:** allow the manual_contains shape the labels' lifetimes need ([#591](https://github.com/vymalo/another-adam-rs/issues/591)) ([d3d35bf](https://github.com/vymalo/another-adam-rs/commit/d3d35bf23a00bda8acf2d70a9f7eca4f89d953e2))
* **otel:** drop the unused logs import that makes clippy red on main ([#573](https://github.com/vymalo/another-adam-rs/issues/573)) ([e6ecb54](https://github.com/vymalo/another-adam-rs/commit/e6ecb54e60e4ca1ec71a0bab1514cdf88a75a110))
* **otel:** only the binaries that export link a TLS provider (ANR-1480) ([#587](https://github.com/vymalo/another-adam-rs/issues/587)) ([7594fbb](https://github.com/vymalo/another-adam-rs/commit/7594fbb6cdc1306e232fd739615afc94d87a5d0a))
* **sessions:** a deleted working session is gone when its round stops (ANR-1229) ([#590](https://github.com/vymalo/another-adam-rs/issues/590)) ([ee7d81d](https://github.com/vymalo/another-adam-rs/commit/ee7d81d7008873e70e9be9e301416ab25e758330))
* **store-postgres:** link the blocking bridge to the module page ([#577](https://github.com/vymalo/another-adam-rs/issues/577)) ([81177f2](https://github.com/vymalo/another-adam-rs/commit/81177f29b5f9e34f8dba935abab1d8336afdde0a))
* the hook programs answer with the protocol's type tag ([#626](https://github.com/vymalo/another-adam-rs/issues/626)) ([9e45a24](https://github.com/vymalo/another-adam-rs/commit/9e45a24a5e5d11c23de4545bb773bf4c970320dd))
* **tools:** the sqlite-probe lock is regenerated, so --locked resolves it ([#583](https://github.com/vymalo/another-adam-rs/issues/583)) ([72ab4d6](https://github.com/vymalo/another-adam-rs/commit/72ab4d6e6cb8d73d6dd5b6f1391eed45ebef0dfa))


### Performance

* **llm-agent:** split builds the head without cloning the history ([#676](https://github.com/vymalo/another-adam-rs/issues/676)) ([3c9291f](https://github.com/vymalo/another-adam-rs/commit/3c9291f87a6a36118beca5a82705da665f9deac4))
* seven cheap wins from the 2026-11-29 scan (ANR-1669) ([#669](https://github.com/vymalo/another-adam-rs/issues/669)) ([dab9224](https://github.com/vymalo/another-adam-rs/commit/dab922411225280e52be87ec2d40d7a4ed70ab49))


### Refactoring

* **core:** the in-memory store and the run signer take std locks (ANR-1613) ([#647](https://github.com/vymalo/another-adam-rs/issues/647)) ([392cb9a](https://github.com/vymalo/another-adam-rs/commit/392cb9a9b0faf16863110305244ef82ae15a38b0))
* **deps:** one tokio feature set in the root workspace (ANR-1614, ANR-1599 check 5) ([#646](https://github.com/vymalo/another-adam-rs/issues/646)) ([8cce0ba](https://github.com/vymalo/another-adam-rs/commit/8cce0ba44ce1fdef630d5cd25e84e0d95d447898))
* **deps:** pin the shared third-party crates in the root workspace (ANR-1600) ([#643](https://github.com/vymalo/another-adam-rs/issues/643)) ([d09528d](https://github.com/vymalo/another-adam-rs/commit/d09528d6a3b4e537a2589009d123fbaac2b82df4))
* **model:** adam-model-http and adam-model-testkit, a provider turn binds its wire (ADR 0097 W0, W1) ([#670](https://github.com/vymalo/another-adam-rs/issues/670)) ([2d7a928](https://github.com/vymalo/another-adam-rs/commit/2d7a928b8a6e9f328aaa18c6d28285586f0c2ff5))


### Documentation

* adopt the AA-SSDLC skills ([#692](https://github.com/vymalo/another-adam-rs/issues/692)) ([d488ae7](https://github.com/vymalo/another-adam-rs/commit/d488ae70abde541a037d3bcf9f4a9c5a1b30843c))
* **adr:** 0075's metric table is the code's list, not a second one (ANR-1581) ([a19bfe9](https://github.com/vymalo/another-adam-rs/commit/a19bfe97bc2e5165b02b8b814cbd530b52cfaf1a))
* **adr:** 0075's metric table is the code's list, not a second one (ANR-1581) ([#638](https://github.com/vymalo/another-adam-rs/issues/638)) ([a19bfe9](https://github.com/vymalo/another-adam-rs/commit/a19bfe97bc2e5165b02b8b814cbd530b52cfaf1a))
* **adr:** 0093, the seam between L1 and L2 memory is four ports ([#634](https://github.com/vymalo/another-adam-rs/issues/634)) ([ac65e87](https://github.com/vymalo/another-adam-rs/commit/ac65e8757fbf3f2317fd012247d3988a4c016b7b))
* **adr:** 0094, the adapters are thin and every store operation is a database procedure ([#664](https://github.com/vymalo/another-adam-rs/issues/664)) ([0558d5b](https://github.com/vymalo/another-adam-rs/commit/0558d5b1c68866f01ad8cb44194d55f45e0effb6))
* **adr:** 0095, the stronger tests check every adapter against one model and run on main ([#688](https://github.com/vymalo/another-adam-rs/issues/688)) ([5d8a49b](https://github.com/vymalo/another-adam-rs/commit/5d8a49b7a56ab1bd8ec362fd8bf237b8c76aa1b8))
* **adr:** 0096, the promotion pass is a port with a built-in and an A2A delegating adapter ([#666](https://github.com/vymalo/another-adam-rs/issues/666)) ([9d47a62](https://github.com/vymalo/another-adam-rs/commit/9d47a62ac035d297be76dc3920a72f403ee366a8))
* **adr:** 0097, three model wires, Responses by default, and a switch warns ([#668](https://github.com/vymalo/another-adam-rs/issues/668)) ([e83fc43](https://github.com/vymalo/another-adam-rs/commit/e83fc43c3cd3e8135013acd634ca637072274b95))
* **adr:** 0098, a model call has an urgency and each provider declares what it can serve ([#681](https://github.com/vymalo/another-adam-rs/issues/681)) ([444245f](https://github.com/vymalo/another-adam-rs/commit/444245f17d2d7f4aca4dd7093ee69688483ab2f1))
* **adr:** 0099, adam is configured by a file, and the environment overrides it and carries the secrets ([#686](https://github.com/vymalo/another-adam-rs/issues/686)) ([a385788](https://github.com/vymalo/another-adam-rs/commit/a385788d76f6747a7ea5dc6a39f80b47eb97d7c0))
* **adr:** the owner's answers of 2026-11-29 amend 0096 and 0097 ([#683](https://github.com/vymalo/another-adam-rs/issues/683)) ([1cac2ed](https://github.com/vymalo/another-adam-rs/commit/1cac2ed04de0839090266d7f0ac9725535193e70))
* **coder:** the prompt headroom is 250, not 400 ([#653](https://github.com/vymalo/another-adam-rs/issues/653)) ([0dd6738](https://github.com/vymalo/another-adam-rs/commit/0dd67387eccb5065767dff3bcb2b7a703e70c213))
* **env:** SI_MEMORY is read by adam-agent only, for now ([#540](https://github.com/vymalo/another-adam-rs/issues/540)) ([8932c84](https://github.com/vymalo/another-adam-rs/commit/8932c84b97d976dddcab9c4361de9aedeb2eb5c9))
* **mcp:** a tool call is not retried, and the test that pins it (ANR-1697) ([#677](https://github.com/vymalo/another-adam-rs/issues/677)) ([1c8524d](https://github.com/vymalo/another-adam-rs/commit/1c8524d8db9107f9910939f24180373a3d80cd97))
* **otel:** main's rustdoc builds again — two links that cannot resolve and a table row rustdoc refuses ([#571](https://github.com/vymalo/another-adam-rs/issues/571)) ([c0be716](https://github.com/vymalo/another-adam-rs/commit/c0be71616e371b04ace57064dff59408c85a41ba))
* **parity:** uploads/v1's coder half is served, with its tests (ANR-1209) ([#609](https://github.com/vymalo/another-adam-rs/issues/609)) ([8eb0fe5](https://github.com/vymalo/another-adam-rs/commit/8eb0fe55e1335693390795c9462e181efb066a6d))
* **plugin:** a redundant explicit link that fails rustdoc -D warnings ([#630](https://github.com/vymalo/another-adam-rs/issues/630)) ([1aaa5a3](https://github.com/vymalo/another-adam-rs/commit/1aaa5a3ace785311456d857a76c1ae65c4072780))
* restructure the docs by AA-SSDLC ([#696](https://github.com/vymalo/another-adam-rs/issues/696)) ([d6581ae](https://github.com/vymalo/another-adam-rs/commit/d6581ae432eb2bcb82548834df7adb386583a11d))
* **roadmap:** a roadmap of what is missing, incomplete and long ([#534](https://github.com/vymalo/another-adam-rs/issues/534)) ([0513e94](https://github.com/vymalo/another-adam-rs/commit/0513e9410c511941ce12f4972abd47f594c181b5))
* **store-adapter:** a store keeps the journal entry's signature ([#631](https://github.com/vymalo/another-adam-rs/issues/631)) ([bd6b7cb](https://github.com/vymalo/another-adam-rs/commit/bd6b7cb486ed2d772f05de3e149df5dd3ce78da7))
* the runtime README's worker section, and a dated note under slice 3 in ADR 0076. ([8f071e2](https://github.com/vymalo/another-adam-rs/commit/8f071e25a9de70d9f04adcc9b5caf17c7924f6ef))


### Tests

* **a2a:** the usage counts serialise as whole numbers (ANR-1470) ([#602](https://github.com/vymalo/another-adam-rs/issues/602)) ([dfa045e](https://github.com/vymalo/another-adam-rs/commit/dfa045ef29d4c61c6b6e1da46806861ba02ec6cc))
* **adam-coder:** regenerate the tool table for subagent_close's delete parameter ([#624](https://github.com/vymalo/another-adam-rs/issues/624)) ([523cd1a](https://github.com/vymalo/another-adam-rs/commit/523cd1a0d15b9db5d4f029d35b0ed234c1b771ab))
* **agent:** a stream error waits for a started call, and a replay keeps the order at a lower limit ([#594](https://github.com/vymalo/another-adam-rs/issues/594)) ([ec9a815](https://github.com/vymalo/another-adam-rs/commit/ec9a8157298be79d256d546c377be3fe6fe3b866))
* **coder:** a measured resume budget from process start to the first claim (ANR-759) ([#551](https://github.com/vymalo/another-adam-rs/issues/551)) ([9673ee7](https://github.com/vymalo/another-adam-rs/commit/9673ee74abeca0511501744b2af877aeb43c29fb))
* **coder:** a run opens a window and looks before it says a page works ([#641](https://github.com/vymalo/another-adam-rs/issues/641)) ([1151358](https://github.com/vymalo/another-adam-rs/commit/11513580813c7acb1b685f54f2036e4e14eda1ee))
* **coder:** recalibrate the compaction budget to the prompt it now is ([#580](https://github.com/vymalo/another-adam-rs/issues/580)) ([21b7e6e](https://github.com/vymalo/another-adam-rs/commit/21b7e6ecbcf868f1395e9e193803bd0e50be253b))
* **coder:** start run-signer on loopback in the image smoke (ANR-1313) ([#567](https://github.com/vymalo/another-adam-rs/issues/567)) ([b84e268](https://github.com/vymalo/another-adam-rs/commit/b84e268bb91099e090591b607cf46dd17c772bae))
* **coder:** the prompt fixture carries the current close line (ANR-1518) ([#620](https://github.com/vymalo/another-adam-rs/issues/620)) ([053b402](https://github.com/vymalo/another-adam-rs/commit/053b4024b3a3ff4dad88403744729d3097a4996d))
* **coder:** the tool table carries the skills argument (ANR-214) ([#629](https://github.com/vymalo/another-adam-rs/issues/629)) ([31f4e74](https://github.com/vymalo/another-adam-rs/commit/31f4e740906118cf8d3cbed6d225ea5928579566))
* **dev:** an uploads/v1 e2e — the file goes to the bucket and the artifact names it (ANR-1208) ([8d80b25](https://github.com/vymalo/another-adam-rs/commit/8d80b2552bc677c9d6d2599c30c89ca379224210))
* **dev:** an uploads/v1 e2e — the file goes to the bucket and the artifact names it (ANR-1208) ([#606](https://github.com/vymalo/another-adam-rs/issues/606)) ([8d80b25](https://github.com/vymalo/another-adam-rs/commit/8d80b2552bc677c9d6d2599c30c89ca379224210))
* **env-kubernetes:** an adopted slot keeps its pod when the generation matches (ANR-367) ([#622](https://github.com/vymalo/another-adam-rs/issues/622)) ([3c2037c](https://github.com/vymalo/another-adam-rs/commit/3c2037c8697b0d0f0304c74af93d3ac57c8c2159))
* **hooks:** script the same tool call for every retry, so the run fails as the contract says (ANR-1466) ([#582](https://github.com/vymalo/another-adam-rs/issues/582)) ([e12a31e](https://github.com/vymalo/another-adam-rs/commit/e12a31e6ae9b93767388a4604fbcdc3436dadac5))
* **llm-agent:** read the report before the edit in the refused-edit session test ([#694](https://github.com/vymalo/another-adam-rs/issues/694)) ([4e97527](https://github.com/vymalo/another-adam-rs/commit/4e975272e6896b33298e36fd64ec88dc3bdcd7d8))
* **llm-agent:** the remote-subagent wait's assertion says what the read returned ([#614](https://github.com/vymalo/another-adam-rs/issues/614)) ([69ea1ff](https://github.com/vymalo/another-adam-rs/commit/69ea1ff2a170f7911c9bd3dd7f6f61e6469d5e0d))
* **memory:** the kit proves an empty configured scope is refused by every call (ANR-1415) ([#554](https://github.com/vymalo/another-adam-rs/issues/554)) ([07fba5c](https://github.com/vymalo/another-adam-rs/commit/07fba5caed2922b28b34cdbc6b3ba7624e84e908))
* **model:** the run-key test asks the fake issuer with a real CSR ([#561](https://github.com/vymalo/another-adam-rs/issues/561)) ([f68e640](https://github.com/vymalo/another-adam-rs/commit/f68e640d5d10f01fcc9b0c4fed57e144d4226d63))
* **otel:** the README's instrument table is held to catalogue::EMITTED (ANR-1584) ([4ce9a1d](https://github.com/vymalo/another-adam-rs/commit/4ce9a1d7e0117766b525283f76cfa6b58101f611))
* **otel:** the README's instrument table is held to catalogue::EMITTED (ANR-1584) ([#640](https://github.com/vymalo/another-adam-rs/issues/640)) ([4ce9a1d](https://github.com/vymalo/another-adam-rs/commit/4ce9a1d7e0117766b525283f76cfa6b58101f611))
* **resume:** the A2 run is in flight when SIGTERM lands (ANR-1563) ([#633](https://github.com/vymalo/another-adam-rs/issues/633)) ([3154a17](https://github.com/vymalo/another-adam-rs/commit/3154a17bb2c6da0021d9d494ec1fb74a121901a5))
* **sessions:** the retried edit's script repeats its call, as the retry re-asks the model ([#597](https://github.com/vymalo/another-adam-rs/issues/597)) ([1c7188b](https://github.com/vymalo/another-adam-rs/commit/1c7188b0d0dfb1ab7617c9d8f2ba3880507b543a))
* **store-postgres:** the pool numbers test skips without a database, as Rule 7 says ([#682](https://github.com/vymalo/another-adam-rs/issues/682)) ([320ed42](https://github.com/vymalo/another-adam-rs/commit/320ed42657e4a5ff4d487e69a617df6d121d3362))


### Build System

* **deps:** bump curve25519-dalek to 5.1.0 (RUSTSEC-2026-0620) ([#691](https://github.com/vymalo/another-adam-rs/issues/691)) ([9fef91e](https://github.com/vymalo/another-adam-rs/commit/9fef91e46c9b887d9acc2146c07904e7e8671812))
* **hooks:** the pre-commit hook refuses unformatted Rust ([#663](https://github.com/vymalo/another-adam-rs/issues/663)) ([2350504](https://github.com/vymalo/another-adam-rs/commit/2350504324d06860c1c9ed2ec37c040294b61f64))
* internal crates come from the root workspace ([#650](https://github.com/vymalo/another-adam-rs/issues/650)) ([876ea88](https://github.com/vymalo/another-adam-rs/commit/876ea88c99080d2bd4f03dbe273d9bec8968bb7b))


### Continuous Integration

* a changes job decides whether coder.yml builds the image (ANR-1692) ([#673](https://github.com/vymalo/another-adam-rs/issues/673)) ([222b1a5](https://github.com/vymalo/another-adam-rs/commit/222b1a599b1a220da0c5038fe97818c8e8d4b0a7))
* build the conformance test archive once, run it from both arms (ANR-1670, item 12) ([#671](https://github.com/vymalo/another-adam-rs/issues/671)) ([e6f83ba](https://github.com/vymalo/another-adam-rs/commit/e6f83bac37965e6588107319a7959af377f7d1c5))
* cancel only a closed pull request's own pull_request and push runs ([#649](https://github.com/vymalo/another-adam-rs/issues/649)) ([0d82d4e](https://github.com/vymalo/another-adam-rs/commit/0d82d4e76aad6df3201022d056bf14225f629ddd))
* **coder:** the image build starts beside the checks, and a second job pushes it ([#675](https://github.com/vymalo/another-adam-rs/issues/675)) ([5e885b8](https://github.com/vymalo/another-adam-rs/commit/5e885b8bc9158c2f7c30e3d40efb6e54f8bd0c6c))
* one changes job decides which of ci.yml's jobs run (ANR-1683) ([#672](https://github.com/vymalo/another-adam-rs/issues/672)) ([89dc883](https://github.com/vymalo/another-adam-rs/commit/89dc8839741d148ba5b318ef9e61cc2d67bfc4f8))
* the conformance arms extract the test archive into the checkout, and leave ui to its job ([#684](https://github.com/vymalo/another-adam-rs/issues/684)) ([ae53c43](https://github.com/vymalo/another-adam-rs/commit/ae53c439c1479b97b16c7ba0275cf79f58409df4))


### Chores

* **deny:** allow BSL-1.0, the redis crate's unconditional dependency (ANR-1483) ([#588](https://github.com/vymalo/another-adam-rs/issues/588)) ([983c7f2](https://github.com/vymalo/another-adam-rs/commit/983c7f2272df8ca4c5e808642aac97f1f26a86ad))
* **deploy:** bump coder to sha-024ba0f ([21cf1a4](https://github.com/vymalo/another-adam-rs/commit/21cf1a4bd4df147d51b4ff4321439522a7be88dd))
* **deploy:** bump coder to sha-0558d5b ([965acb0](https://github.com/vymalo/another-adam-rs/commit/965acb0e3043b4aa2b957331f16e66dbce7587f7))
* **deploy:** bump coder to sha-1a40e75 ([6998924](https://github.com/vymalo/another-adam-rs/commit/6998924df510b1b4cd4b4bf1bde6354b13755186))
* **deploy:** bump coder to sha-222b1a5 ([67e5fba](https://github.com/vymalo/another-adam-rs/commit/67e5fbad0a715d46c43c64620ec900c416c20b99))
* **deploy:** bump coder to sha-2350504 ([4744f56](https://github.com/vymalo/another-adam-rs/commit/4744f56b06422fed3b24b15ce74e19c92611e81c))
* **deploy:** bump coder to sha-2a7418a ([2f8ac56](https://github.com/vymalo/another-adam-rs/commit/2f8ac562cc0a610550ad83a59cf4019d8d34754b))
* **deploy:** bump coder to sha-3154a17 ([d5de1e5](https://github.com/vymalo/another-adam-rs/commit/d5de1e568777ebf35a8a7ac40fc1a12af53f0dbd))
* **deploy:** bump coder to sha-3dc7d68 ([51a8c03](https://github.com/vymalo/another-adam-rs/commit/51a8c03e782496ab8f49482a06c9505fafc42036))
* **deploy:** bump coder to sha-430718b ([cd4bc00](https://github.com/vymalo/another-adam-rs/commit/cd4bc00de1060a8b7a46360731073824438cdd85))
* **deploy:** bump coder to sha-4ce9a1d ([684c591](https://github.com/vymalo/another-adam-rs/commit/684c591499fe6af712cd0effdc88de664df07097))
* **deploy:** bump coder to sha-4fcf32d ([88aac11](https://github.com/vymalo/another-adam-rs/commit/88aac11c1f4aa59b1af979e22eba5ebc5223a72e))
* **deploy:** bump coder to sha-5e885b8 ([7fdc4dc](https://github.com/vymalo/another-adam-rs/commit/7fdc4dca7053a231dcea3395226b24d1f7c78a55))
* **deploy:** bump coder to sha-6ba5e92 ([cb82c7a](https://github.com/vymalo/another-adam-rs/commit/cb82c7a9ec98f96ae0600bec88b8f70178cb6eed))
* **deploy:** bump coder to sha-72c7b8e ([6d89315](https://github.com/vymalo/another-adam-rs/commit/6d893156efe7e69670de7f1f42e70f54569318e8))
* **deploy:** bump coder to sha-8cce0ba ([88ddaa9](https://github.com/vymalo/another-adam-rs/commit/88ddaa91fa507c58699242878035454ebb292e40))
* **deploy:** bump coder to sha-96da645 ([28d338b](https://github.com/vymalo/another-adam-rs/commit/28d338b20d7893c0af9972408059bc27da1dc997))
* **deploy:** bump coder to sha-a19bfe9 ([66aa4d9](https://github.com/vymalo/another-adam-rs/commit/66aa4d9842b607a5088ae3561545a46d527bcd90))
* **deploy:** bump coder to sha-aa67bf6 ([9ad5b05](https://github.com/vymalo/another-adam-rs/commit/9ad5b0531ecfc3ada66e3ca67788fddea2adc836))
* **deploy:** bump coder to sha-ae53c43 ([ab6ffd7](https://github.com/vymalo/another-adam-rs/commit/ab6ffd731299edcbde280a786076affcadb4e605))
* **deploy:** bump coder to sha-c524257 ([43a3227](https://github.com/vymalo/another-adam-rs/commit/43a3227757448468988e965c8b13f79f41c92b4f))
* **deploy:** bump coder to sha-e6ce601 ([f6e6587](https://github.com/vymalo/another-adam-rs/commit/f6e658726e53e673a900f7390691ac0d39e2f042))
* **deploy:** bump coder to sha-ede8da3 ([593c225](https://github.com/vymalo/another-adam-rs/commit/593c225e76d2756497f7c34aa4662e09f39d078c))
* **deploy:** bump coder to sha-f2b7f84 ([5f38b9e](https://github.com/vymalo/another-adam-rs/commit/5f38b9ec0a968da291f9a6a0fe1bfa10cc9d797e))
* **deploy:** bump coder to sha-f37ce33 ([c9a72cb](https://github.com/vymalo/another-adam-rs/commit/c9a72cb8495eb5a49de29397204e2cf1f6de0afc))
* **deploy:** bump coder to sha-f4a1e08 ([7bb63e8](https://github.com/vymalo/another-adam-rs/commit/7bb63e81fbfce4975d03fff24f78de3b0dc97fad))
* **deploy:** bump coder to sha-f6824bb ([4914bbc](https://github.com/vymalo/another-adam-rs/commit/4914bbc4f64a3fcacca6f4312de9b31b8da83e76))
* **deploy:** bump coder to sha-ff3babf ([50666b0](https://github.com/vymalo/another-adam-rs/commit/50666b074710eb2fbc02f3e81bbfc21805dd253a))

## [0.7.0](https://github.com/vymalo/another-adam-rs/compare/v0.6.0...v0.7.0) (2026-11-27)


### Features

* **adam-agent:** --version and --help answer before any configuration (ANR-1203) ([#496](https://github.com/vymalo/another-adam-rs/issues/496)) ([5ac1037](https://github.com/vymalo/another-adam-rs/commit/5ac1037797ea447bcd032b747a3c0e7629a0d70d))
* **adam-llm-agent:** a session's tools and deny_tools (ADR 0054 slice 3) ([#501](https://github.com/vymalo/another-adam-rs/issues/501)) ([d328128](https://github.com/vymalo/another-adam-rs/commit/d3281289aa6c63e9125f44d19176d367cf26da97))
* **assembly:** the system prompt documents the session tools (ANR-208) ([#499](https://github.com/vymalo/another-adam-rs/issues/499)) ([d142a6e](https://github.com/vymalo/another-adam-rs/commit/d142a6ee3e3122502f2f7e9381fc5929ec17875b))
* **deploy:** generate the turn key in the cluster and push it to AWS (ANR-1305) ([#507](https://github.com/vymalo/another-adam-rs/issues/507)) ([5883708](https://github.com/vymalo/another-adam-rs/commit/588370857dd8f1db3ab878e7ab41631d8e43f8ca))
* **hooks:** the adam-hooks/1 adapter, a program on stdio (ADR 0050 P1) ([#502](https://github.com/vymalo/another-adam-rs/issues/502)) ([d73cc74](https://github.com/vymalo/another-adam-rs/commit/d73cc741dc0b0942a1a8a8c126b9fc63541b147b))
* **llm-agent:** a session's report matches its report_schema (ANR-220) ([#503](https://github.com/vymalo/another-adam-rs/issues/503)) ([e31cd54](https://github.com/vymalo/another-adam-rs/commit/e31cd54e6f443dd67b636ae881365faae46c8ab6))
* **mcp:** add initial MCP server configuration ([1116856](https://github.com/vymalo/another-adam-rs/commit/11168568ce64302b1d7a811625168fb85204c0c8))
* **memory:** the L1 SiMemory port, its testkit and the in-folder adapter ([#497](https://github.com/vymalo/another-adam-rs/issues/497)) ([6fe5642](https://github.com/vymalo/another-adam-rs/commit/6fe56423a001c41775180b9a96025117aa453830))
* **sessions:** a deleted session is gone from every listing and every tool ([#498](https://github.com/vymalo/another-adam-rs/issues/498)) ([a96fdea](https://github.com/vymalo/another-adam-rs/commit/a96fdea7b32a872a563abfec03a19a5bd9d4757f))
* **sessions:** a session's instructions follow the folder's, under a heading ([#500](https://github.com/vymalo/another-adam-rs/issues/500)) ([f4fea7b](https://github.com/vymalo/another-adam-rs/commit/f4fea7b121005908605bba986ece3a9f354c4b65))
* **store-postgres:** the claim is a database function, schema version 9 (ADR 0082 P2) ([#494](https://github.com/vymalo/another-adam-rs/issues/494)) ([59d36b9](https://github.com/vymalo/another-adam-rs/commit/59d36b96fb44550ae2e1a4819c90c203c205139c))
* **store-postgres:** the served document is a virtual column, schema version 8 (ADR 0082 P1) ([#482](https://github.com/vymalo/another-adam-rs/issues/482)) ([56c47a6](https://github.com/vymalo/another-adam-rs/commit/56c47a6280f5d245e5825145b53f25fd34445816))


### Bug Fixes

* **adam-runtime:** name the deleted header flag in the literals slice 5a left behind ([#508](https://github.com/vymalo/another-adam-rs/issues/508)) ([f0a32f9](https://github.com/vymalo/another-adam-rs/commit/f0a32f983781b1b54241db6f0b49dd4dd60f3c62))
* **ci:** release.yml reads no unused field, so actionlint is green again ([#512](https://github.com/vymalo/another-adam-rs/issues/512)) ([749de8b](https://github.com/vymalo/another-adam-rs/commit/749de8b0d0d57721fe026fcb4403a888506dbe27))
* **ci:** the release commit keeps its coder.yml run and the gate reads the image job ([#493](https://github.com/vymalo/another-adam-rs/issues/493)) ([03e7bcd](https://github.com/vymalo/another-adam-rs/commit/03e7bcda64e02a7f03b1f78d8d8dcbaf5e146d7c))
* **coder:** a publication made while the server is indexing is not final (ANR-1185) ([#484](https://github.com/vymalo/another-adam-rs/issues/484)) ([af7459f](https://github.com/vymalo/another-adam-rs/commit/af7459f33d262355535c4da9f5353dedd0303233))
* **docs:** pin mermaid 11.17.2, so the site's diagrams render again (ANR-1189) ([#492](https://github.com/vymalo/another-adam-rs/issues/492)) ([38058c5](https://github.com/vymalo/another-adam-rs/commit/38058c5da637ccc2acd7cfba8e7e4d02e061cf27))
* **memory:** record and observe refuse another scope's file ([#506](https://github.com/vymalo/another-adam-rs/issues/506)) ([301df16](https://github.com/vymalo/another-adam-rs/commit/301df16b73de0827fdbd7cb68fca669bc7ade2b7))
* **runtime:** the session test fixture names the deleted field ([#498](https://github.com/vymalo/another-adam-rs/issues/498) missed it) ([#511](https://github.com/vymalo/another-adam-rs/issues/511)) ([21cdf8c](https://github.com/vymalo/another-adam-rs/commit/21cdf8cdd5d9de160d7786b6fd99b5104deb23c3))
* **sessions:** delete implies cancel, so a working session is deleted ([#505](https://github.com/vymalo/another-adam-rs/issues/505)) ([f7d7cd8](https://github.com/vymalo/another-adam-rs/commit/f7d7cd813d12b02a47a9f647ea9999eba6572a0e))


### Documentation

* **adr:** 0085, an agent keeps the network tier a message names ([#514](https://github.com/vymalo/another-adam-rs/issues/514)) ([5be7a4c](https://github.com/vymalo/another-adam-rs/commit/5be7a4c0ceb59406c650dc8336eccfbc3520ead9))
* **adr:** ADR 0076 is accepted, with the owner's seven answers ([#513](https://github.com/vymalo/another-adam-rs/issues/513)) ([48a0088](https://github.com/vymalo/another-adam-rs/commit/48a0088b31c00e676441ce91441ca329a501acaa))
* **adr:** isolation is a port, with the coder as one adapter (ANR-1288) ([#516](https://github.com/vymalo/another-adam-rs/issues/516)) ([2ff069b](https://github.com/vymalo/another-adam-rs/commit/2ff069b2c9fbb8af08f868cd82fea3035eeb7622))
* **guides:** the long detail sits in "In depth" blocks (ANR-1188) ([#489](https://github.com/vymalo/another-adam-rs/issues/489)) ([4195974](https://github.com/vymalo/another-adam-rs/commit/419597404346fb655b8dea02630a35e72013ab5a))
* **hooks:** plugins: and audit in the agent-folder docs and skill (ANR-699) ([#515](https://github.com/vymalo/another-adam-rs/issues/515)) ([c4afee3](https://github.com/vymalo/another-adam-rs/commit/c4afee3362cffc1c9cb06b36633aaff34510a7d3))
* **reference:** the parity table uses the shared status legend (ANR-1187) ([#488](https://github.com/vymalo/another-adam-rs/issues/488)) ([71ec680](https://github.com/vymalo/another-adam-rs/commit/71ec6801c0718edbfe0444b041621446e188b55a))
* **site:** the conventions v3 and the shared theme pieces (ANR-1086) ([#486](https://github.com/vymalo/another-adam-rs/issues/486)) ([bd96ca1](https://github.com/vymalo/another-adam-rs/commit/bd96ca1586a43b363cd976c5496c42f494ced26c))


### Tests

* **coder:** the LSP indexing tests assert the shape, not the runner's seconds ([#510](https://github.com/vymalo/another-adam-rs/issues/510)) ([4d10caf](https://github.com/vymalo/another-adam-rs/commit/4d10caf965b27bed227697272bad8b5e853488f9))
* **docs-check:** fail on an unclosed ::: in-depth, as the plugin's comment says ([#491](https://github.com/vymalo/another-adam-rs/issues/491)) ([f53dd04](https://github.com/vymalo/another-adam-rs/commit/f53dd04c3b387a276bd53d916a86575e218e80a6))


### Continuous Integration

* **docs:** run the in-depth container's tests, as its header says ([#490](https://github.com/vymalo/another-adam-rs/issues/490)) ([e042b78](https://github.com/vymalo/another-adam-rs/commit/e042b78d7f0f7d0fcd2ae8f5ef4d75cdc3fa8026))


### Chores

* **deploy:** bump coder to sha-38058c5 ([ed611c5](https://github.com/vymalo/another-adam-rs/commit/ed611c54eb779054a6a0abc146b4120e6fa618be))
* **deploy:** bump coder to sha-59d36b9 ([34e38dc](https://github.com/vymalo/another-adam-rs/commit/34e38dccc1d88553ccd32864cef3606a9f78ab1c))
* **deploy:** bump coder to sha-b8809e5 ([f2de1cb](https://github.com/vymalo/another-adam-rs/commit/f2de1cbe454b8cd6d167f11a9ca01a075876b501))

## [0.6.0](https://github.com/vymalo/another-adam-rs/compare/v0.5.0...v0.6.0) (2026-11-27)


### Features

* **a2a:** agent-mode/v1 — folder modes, the extension, activation ([#465](https://github.com/vymalo/another-adam-rs/issues/465)) ([2c2b551](https://github.com/vymalo/another-adam-rs/commit/2c2b551d8887f5cef3c07f48f0140a72ad2cd9ad))
* **adam-engine:** approvals: a host's hook asks and the host answers yes or no (ADR 0047 slice 5) ([#479](https://github.com/vymalo/another-adam-rs/issues/479)) ([6608124](https://github.com/vymalo/another-adam-rs/commit/660812488fcb1eda6d6f69e203fdb43bf2b0d6ca))
* **adam-llm-agent:** a hook's Ask parks the run for the person's approval (ADR 0050, slice H8) ([#478](https://github.com/vymalo/another-adam-rs/issues/478)) ([75ea531](https://github.com/vymalo/another-adam-rs/commit/75ea5315f8dd68b2711e9505fa496866f7f62bea))
* **service:** serve the activity route on a listener of its own, with its own tokens (ADR 0083) ([#474](https://github.com/vymalo/another-adam-rs/issues/474)) ([707d597](https://github.com/vymalo/another-adam-rs/commit/707d597c64924037e8fbf9a5b536c5b0802e810e))
* **store-postgres:** PostgreSQL 18 is the floor, schema version 7 and the AD SQLSTATEs (ADR 0082 P0) ([#476](https://github.com/vymalo/another-adam-rs/issues/476)) ([be80064](https://github.com/vymalo/another-adam-rs/commit/be8006477e2051592c9e8a3e64dbdafa0811e0e5))


### Bug Fixes

* **release:** the release sync renders the chart goldens again, so their checksums move with the version ([#480](https://github.com/vymalo/another-adam-rs/issues/480)) ([b8809e5](https://github.com/vymalo/another-adam-rs/commit/b8809e5f2ad9ed02fe3f6ac62fc3fbeed6869778))


### Documentation

* **skills:** the adam-a2a-extensions skill lists agent-mode/v1 ([#481](https://github.com/vymalo/another-adam-rs/issues/481)) ([baefe11](https://github.com/vymalo/another-adam-rs/commit/baefe118de56c88f925c198076be5259cedfb957))


### Continuous Integration

* **release:** release-please, signed coder images X.Y.Z and the chart as OCI on a tag, and commit lint (ADR 0084) ([#475](https://github.com/vymalo/another-adam-rs/issues/475)) ([b5d1c7e](https://github.com/vymalo/another-adam-rs/commit/b5d1c7eb56e6162348ac94495be1ba400b7a54eb))


### Chores

* **deploy:** bump coder to sha-2c2b551 ([908f3f1](https://github.com/vymalo/another-adam-rs/commit/908f3f13c734c02078ed037ed04c2529ffc43790))
* **deploy:** bump coder to sha-6608124 ([e8809b4](https://github.com/vymalo/another-adam-rs/commit/e8809b4d228126e076cfc5ba491adb98378d2ed0))
* **deploy:** bump coder to sha-75ea531 ([41e49b0](https://github.com/vymalo/another-adam-rs/commit/41e49b0f37e85666ecbcab068fbee7cff707af80))
* **deploy:** bump coder to sha-b5d1c7e ([14c8bcd](https://github.com/vymalo/another-adam-rs/commit/14c8bcd46e45055f86ffa15d50b59c5cf5d82725))
* **deploy:** bump coder to sha-be80064 ([78ae145](https://github.com/vymalo/another-adam-rs/commit/78ae145c79605f3efa7910ecc9a297d323ed6811))
* **deploy:** bump coder to sha-ce99d98 ([71ea0bf](https://github.com/vymalo/another-adam-rs/commit/71ea0bf70697b6b739b3de8939b8acff02e9498e))
