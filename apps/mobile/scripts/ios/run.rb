# Generate a standalone UI test target so Expo prebuild can recreate ios/ freely.
require "tmpdir"
require "xcodeproj"

device, results = ARGV
abort "Usage: ruby run.rb SIMULATOR_UDID RESULT.xcresult" unless results && ARGV.length == 2
Dir.mktmpdir("relay-ui") do |dir|
  project = Xcodeproj::Project.new(File.join(dir, "Smoke.xcodeproj"))
  target = project.new_target(:ui_test_bundle, "Smoke", :ios, "27.2")
  target.add_file_references([project.main_group.new_file(File.join(__dir__, "StoreTests.swift"))])
  target.build_configurations.each do |config|
    config.build_settings.update(
      "GENERATE_INFOPLIST_FILE" => "YES",
      "PRODUCT_BUNDLE_IDENTIFIER" => "com.relay.crew.smoke",
      "SWIFT_VERSION" => "6.0",
      "TARGETED_DEVICE_FAMILY" => "1,2"
    )
  end
  project.save
  scheme = Xcodeproj::XCScheme.new
  scheme.add_build_target(target)
  scheme.add_test_target(target)
  scheme.save_as(project.path, "Smoke")
  system("xcodebuild", "test", "-project", project.path.to_s, "-scheme", "Smoke",
         "-destination", "platform=iOS Simulator,id=#{device}",
         "-parallel-testing-enabled", "NO", "-resultBundlePath", results,
         "-derivedDataPath", File.join(dir, "DerivedData"), exception: true)
end
