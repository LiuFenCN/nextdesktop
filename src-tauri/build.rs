// Request highestAvailable execution: NextDesktop must be able to control
// elevated windows (SetForegroundWindow/PrintWindow are silently rejected
// by UIPI otherwise — Watt Toolkit etc. run elevated).
//
// `NEXDESK_ASMANIFEST=asInvoker` builds a variant that stays unelevated. That
// exists purely so a non-elevated shell can still drive the app with
// SetWindowPos / PrintWindow while debugging the glass corners: an elevated
// window is off limits to a normal shell, which made "look at it yourself"
// impossible. It is opt-in and never used for the shipping build.

const APP_MANIFEST_ELEVATED: &str = r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="highestAvailable" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}" />
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}" />
    </application>
  </compatibility>
</assembly>
"#;

const APP_MANIFEST_ASINVOKER: &str = r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}" />
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}" />
    </application>
  </compatibility>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-env-changed=NEXDESK_ASMANIFEST");
    // tauri-build embeds `icons/icon.ico` as the exe's file icon but never
    // watches that file, so regenerating the icons left every later build
    // shipping the icon the *first* build had picked up — the tray panel's
    // file-icon lookup kept showing the placeholder long after the real one
    // landed on disk.
    println!("cargo:rerun-if-changed=icons");
    let as_invoker = std::env::var("NEXDESK_ASMANIFEST")
        .map(|v| v.eq_ignore_ascii_case("asInvoker"))
        .unwrap_or(false);
    // The runtime self-elevation check compiles only into the elevated
    // variant; the asInvoker debug build must stay Medium on purpose.
    println!("cargo:rustc-check-cfg=cfg(manifest_elevated)");
    if !as_invoker {
        println!("cargo:rustc-cfg=manifest_elevated");
    }
    let manifest = if as_invoker {
        APP_MANIFEST_ASINVOKER
    } else {
        APP_MANIFEST_ELEVATED
    };
    let attrs = tauri_build::Attributes::new().windows_attributes(
        tauri_build::WindowsAttributes::new().app_manifest(manifest),
    );
    tauri_build::try_build(attrs).expect("tauri build failed");
}
