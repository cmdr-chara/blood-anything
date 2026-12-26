# Port a stateful JSX component

Use this path when the component consists of nested panels, literal labels, numeric outputs and buttons. Read the original component first. For unsupported projects use the [whole-app workflow](whole-app.md). For label-only inventory across other UI frameworks see [workspace.md](workspace.md).

## Build

Use Python 3.12 with requirements-ast.txt installed in the active virtual environment. From the repository root, choose a fresh target for each command.

~~~sh
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" app examples/app/Desk.jsx sources
python3 "$BA" app examples/app/Desk.jsx preview --mobile
python3 "$BA" app examples/app/Desk.jsx native --desktop
~~~

By default the command reads JSX without executing it, then generates a layout and action inventory in app.json, a desktop UI package and web action sources. All output goes to a new directory. A failed requested build stops publication of the directory.

- With --web, Blood compiles the actions into WebAssembly. Open web/index.html locally. The HTML embeds the module, renders the layout and handles events. JavaScript holds the state and calls the Blood exports. Use Blood 0.0.23, Clang 19 and wasm-ld 19. Put LLVM 19 first on PATH or set BLOOD_WASM_LD to the absolute path of the linker.
- With --mobile, the same offline page is bundled into an Android WebView and an iOS Simulator WKWebView project. On Android install platform 35, build-tools 35.0.0 and a JDK. Set ANDROID_HOME and run `bash preview/android/build.sh`. The output is android/build/preview.apk signed with an expendable debug key. On an Apple Silicon Mac with Xcode run `bash preview/ios/build.sh` to produce ios/build/Preview.app. Neither is a store distribution. All generated hosts share a preview identifier. Use disposable devices.
- With --desktop the command resolves the official ui and ui.app packages, checks the generated source and builds desktop/app. This requires network access to the package source, a compatible C toolchain and native libraries. Review the manifest and dependencies before building. Desktop uses Blood widgets and message dispatch.
- On Linux, Clang can reject inline assembly from `UI_LINUX_DEP_LIB` in Blood 0.0.23. For this diagnostic, `--desktop` uses Git to fetch the official release into a temporary directory, checks its commit and builds the generated source as a member of that workspace. Use the CLI command above to repeat this build. [Upstream fix](https://github.com/anomalyco/blood/commit/d2d2f5b5952338e4dd788873ef3219b678f96f81)

MCP exposes app_port with --allow-write. The app_build tool needs --allow-write and --allow-run. It builds the web output and takes optional desktop and mobile booleans. Neither tool installs apps or starts devices.

## Supported contract

The input has a single default function with no props, an optional React import, one or more integer useState declarations and one JSX return. State changes use direct setter calls with integer literals or an addition or subtraction from the same field. Use values within signed 32-bit range at every step. JavaScript number semantics outside that range are not preserved. Generated layouts support main, div, section, h1, h2, p, span, output and button. Containers default to columns and accept className="row" or className="column". Use plain single-line text and simple state interpolations. The importer provides its own styles.

Custom components, arbitrary CSS, routing, effects, API calls, persistence and complex expressions need manual ports. There is no general JavaScript runtime in the desktop app. Always compare the actions, text, focus behavior and layout on the intended platforms.

## Reproduce the sample check

The following command executes trusted example code. Only run it after review.

~~~sh
npm install --prefix examples/app --no-save --ignore-scripts --no-audit --no-fund react@18.3.1 react-dom@18.3.1 esbuild@0.25.12 playwright-core@1.56.1
CHROME="$(command -v google-chrome)" node examples/app/compare.cjs preview/web/index.html
~~~

The check mounts the original React component and the generated page separately. It compares headings, labels, outputs and buttons at startup and after eight actions at each of two viewport sizes. It also checks horizontal overflow. It does not assert pixel identity. In the mobile CI jobs a test-only script drives a shorter sequence inside each WebView. The sample can be tested offline without the CI script.
