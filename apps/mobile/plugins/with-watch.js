// Adds the watch apps to the generated native projects. Their sources stay in ../watch and are not copied.
const { withXcodeProject, withSettingsGradle, withProjectBuildGradle } = require("expo/config-plugins");

// Not "RelayWatch": the phone's native module is a pod of that name.
const WATCH = "RelayWatchApp";
const WIDGET = "RelayWatchTally";

function withWatchTargets(config) {
  return withXcodeProject(config, (mod) => {
    const project = mod.modResults;
    const objects = project.hash.project.objects;
    if (Object.values(objects.PBXNativeTarget).some((t) => t.name === WATCH)) return mod;

    const add = (isa, fields, comment) => {
      const id = project.generateUuid();
      objects[isa] ??= {};
      objects[isa][id] = { isa, ...fields };
      if (comment) objects[isa][`${id}_comment`] = comment;
      return id;
    };
    const quoted = (text) => `"${text}"`;
    const root = objects.PBXProject[project.getFirstProject().uuid];
    const group = add("PBXGroup", { children: [], name: WATCH, sourceTree: quoted("<group>") }, WATCH);
    objects.PBXGroup[root.mainGroup].children.push({ value: group, comment: WATCH });
    const files = new Map();
    const file = (path, type) => {
      if (!files.has(path)) {
        const name = path.split("/").pop();
        const id = add("PBXFileReference", { lastKnownFileType: type, name: quoted(name), path: quoted(`../watch/ios/${path}`), sourceTree: "SOURCE_ROOT" }, name);
        objects.PBXGroup[group].children.push({ value: id, comment: name });
        files.set(path, id);
      }
      return files.get(path);
    };
    const built = (fileRef, name, settings) => ({ value: add("PBXBuildFile", { fileRef, ...(settings ? { settings } : {}) }, name), comment: name });
    const phase = (isa, items, comment, extra = {}) => ({
      value: add(isa, { buildActionMask: 2147483647, files: items, runOnlyForDeploymentPostprocessing: 0, ...extra }, comment),
      comment,
    });

    const version = quoted(config.ios?.buildNumber ?? "1");
    const target = (name, productType, extension, bundle, sources, resources, settings) => {
      const productName = `${name}.${extension}`;
      const product = add("PBXFileReference", {
        explicitFileType: extension === "app" ? "wrapper.application" : quoted("wrapper.app-extension"),
        includeInIndex: 0,
        path: quoted(productName),
        sourceTree: "BUILT_PRODUCTS_DIR",
      }, productName);
      objects.PBXGroup[root.productRefGroup].children.push({ value: product, comment: productName });
      const shared = {
        CODE_SIGN_ENTITLEMENTS: quoted("../watch/ios/Watch.entitlements"),
        CODE_SIGN_STYLE: "Automatic",
        CURRENT_PROJECT_VERSION: version,
        GENERATE_INFOPLIST_FILE: "YES",
        MARKETING_VERSION: quoted(config.version ?? "1.0"),
        PRODUCT_BUNDLE_IDENTIFIER: quoted(bundle),
        PRODUCT_NAME: quoted("$(TARGET_NAME)"),
        SDKROOT: "watchos",
        SKIP_INSTALL: "YES",
        SWIFT_VERSION: "5.0",
        TARGETED_DEVICE_FAMILY: "4",
        WATCHOS_DEPLOYMENT_TARGET: "10.0",
        ...settings,
      };
      const configurations = ["Debug", "Release"].map((kind) => ({
        value: add("XCBuildConfiguration", {
          name: kind,
          buildSettings: { ...shared, ...(kind === "Debug" ? { SWIFT_OPTIMIZATION_LEVEL: quoted("-Onone") } : {}) },
        }, kind),
        comment: kind,
      }));
      const list = add("XCConfigurationList", { buildConfigurations: configurations, defaultConfigurationIsVisible: 0, defaultConfigurationName: "Release" }, `Build configuration list for ${name}`);
      const id = add("PBXNativeTarget", {
        name: quoted(name),
        productName: quoted(name),
        productReference: product,
        productType: quoted(productType),
        buildConfigurationList: list,
        buildPhases: [
          phase("PBXSourcesBuildPhase", sources.map((p) => built(file(p, "sourcecode.swift"), p)), "Sources"),
          phase("PBXFrameworksBuildPhase", [], "Frameworks"),
          phase("PBXResourcesBuildPhase", resources.map((p) => built(file(p, "folder.assetcatalog"), p)), "Resources"),
        ],
        buildRules: [],
        dependencies: [],
      }, name);
      root.targets.push({ value: id, comment: name });
      return { id, product, productName };
    };

    /** Builds `child` with `parent` and copies it inside. */
    const embed = (parentId, child, title, dstSubfolderSpec, dstPath) => {
      const parent = objects.PBXNativeTarget[parentId];
      const proxy = add("PBXContainerItemProxy", {
        containerPortal: project.hash.project.rootObject,
        proxyType: 1,
        remoteGlobalIDString: child.id,
        remoteInfo: quoted(child.productName),
      }, "PBXContainerItemProxy");
      parent.dependencies.push({ value: add("PBXTargetDependency", { target: child.id, targetProxy: proxy }, "PBXTargetDependency"), comment: "PBXTargetDependency" });
      const copy = phase(
        "PBXCopyFilesBuildPhase",
        [built(child.product, child.productName, { ATTRIBUTES: ["RemoveHeadersOnCopy"] })],
        quoted(title),
        { name: quoted(title), dstSubfolderSpec, dstPath: quoted(dstPath) },
      );
      // Ahead of React Native's script phases, or Xcode finds a cycle between them.
      const at = parent.buildPhases.findIndex((p) => p.comment.includes("Resources"));
      parent.buildPhases.splice(at < 0 ? parent.buildPhases.length : at + 1, 0, copy);
    };

    const bundle = `${config.ios.bundleIdentifier}.watchkitapp`;
    const widget = target(WIDGET, "com.apple.product-type.app-extension", "appex", `${bundle}.tally`,
      ["Shared/CrewState.swift", "Widget/TallyWidget.swift"], [], { INFOPLIST_FILE: quoted("../watch/ios/Widget-Info.plist") });
    const watch = target(WATCH, "com.apple.product-type.application", "app", bundle,
      ["Shared/CrewState.swift", "App/RelayWatchApp.swift"], ["App/Assets.xcassets"], {
        INFOPLIST_FILE: quoted("../watch/ios/App-Info.plist"),
        INFOPLIST_KEY_CFBundleDisplayName: quoted(config.name),
        ASSETCATALOG_COMPILER_APPICON_NAME: "AppIcon",
      });
    embed(watch.id, widget, "Embed Foundation Extensions", 13, "");
    const phone = project.getFirstTarget().uuid;
    embed(phone, watch, "Embed Watch Content", 16, "$(CONTENTS_FOLDER_PATH)/Watch");
    return mod;
  });
}

function withWearModule(config) {
  config = withSettingsGradle(config, (mod) => {
    if (!mod.modResults.contents.includes("include ':wear'")) {
      mod.modResults.contents += "\ninclude ':wear'\nproject(':wear').projectDir = new File(rootDir, '../watch/wear')\n";
    }
    return mod;
  });
  return withProjectBuildGradle(config, (mod) => {
    const line = "classpath('org.jetbrains.kotlin:kotlin-gradle-plugin')";
    const contents = mod.modResults.contents;
    if (contents.includes("compose-compiler-gradle-plugin")) return mod;
    const found = contents.match(/^.*org\.jetbrains\.kotlin:kotlin-gradle-plugin.*$/m);
    if (!found) throw new Error(`with-watch: android/build.gradle has no ${line}`);
    mod.modResults.contents = contents.replace(found[0], `${found[0]}\n    classpath(kotlinVersion ? "org.jetbrains.kotlin:compose-compiler-gradle-plugin:$kotlinVersion" : 'org.jetbrains.kotlin:compose-compiler-gradle-plugin')`);
    return mod;
  });
}

module.exports = (config) => withWearModule(withWatchTargets(config));
