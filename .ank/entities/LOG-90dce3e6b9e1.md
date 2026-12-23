---
id: LOG-90dce3e6b9e1
type: log
title: "Hostile projects: names of a project became paths unchecked, and a WRAPPER_NAME of '../../x'"
created: 2026-12-23T01:28:23Z
author: worker-b08c
scope:
  - rust/crates/compote/**
about: TASK-b08c7e77fd0f
seq: 7
schema: 4
version: 1
---

 deleted a folder outside (seen in a test). Now build/guard.rs: plan refuses a product, executable, module or file name that is not one plain name (Windows devices included), an app's wrapper must end with .app (compote/crashes was removable), target and project names are made safe instead since Xcode lets them hold anything, TARGET_TEMP_DIR and the other build directories cannot be set by the project, every write is checked to stay inside, and a link left in compote's build directory stops the build, except in SwiftPM's own .build, which makes links itself. The SwiftPM app had the same with product names, CFBundleExecutable and resource bundle names. Known limits: links inside a .build that the project brings are not checked; the package manifests and --scripts run execute the project's code anyway.
