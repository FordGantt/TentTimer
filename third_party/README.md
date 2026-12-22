# Third-party software and fonts · 第三方组件与字体

TentTimer 源码的 MIT 许可与第三方组件的许可分开适用。下列清单对应 Windows x64 自包含发行包。请在使用和再分发前核对随附条款，保留版权和许可声明。应用图稿的说明见仓库根目录的 NOTICE，二进制包内为 NOTICE.txt。

The Windows x64 package includes third-party software and fonts under their own terms. Keep the applicable notices and licenses with redistributions. See the root NOTICE for artwork credits. The [machine-readable inventory](runtime.json) lists the exact package and runtime-pack versions from the self-contained application.

## Windows runtime terms / Windows 运行时条款

The Windows runtime contains files under different licenses, even when a runtime package's NuGet metadata says MIT. Microsoft documents these exceptions in its [.NET Windows licensing guide](https://github.com/dotnet/core/blob/main/license-information-windows.md) and [redistribution guidance](https://github.com/dotnet/core/blob/main/license-information.md#redistribution).

| Files | Applicable terms |
| --- | --- |
| `coreclr.dll`, `Microsoft.DiaSymReader.Native.amd64.dll`, `PresentationNative_cor3.dll`, `vcruntime140_cor3.dll`, `wpfgfx_cor3.dll` | [Microsoft .NET Library license](licenses/dotnet-Library-Windows.txt) |
| `D3DCompiler_47_cor3.dll` | [Windows SDK license](https://learn.microsoft.com/en-us/legal/windows-sdk/license) and [redistribution list](https://learn.microsoft.com/en-us/legal/windows-sdk/redist) |
| Other .NET runtime files per Microsoft's guide | [.NET MIT](licenses/dotnet-MIT.txt) and third-party notices for the [runtime](licenses/dotnet-Runtime-NOTICES.txt), [WPF](licenses/dotnet-WPF-NOTICES.txt) and [Windows Forms](licenses/dotnet-WinForms-NOTICES.txt) |

Windows 运行时包含适用微软单独条款的文件。请查阅上表，尤其注意再分发、版权标记、适用平台和经销商及最终用户接受条款的要求。不同意相关许可条款时，请勿使用或分发对应文件。

Review the Microsoft terms before using or distributing these binaries. Their distribution requirements include retaining applicable notices and obtaining agreement to protective terms from distributors and external end users. Do not use or distribute covered files if you do not accept their terms.

## Application components / 程序组件

| Component | Included terms and notices |
| --- | --- |
| [Avalonia](https://github.com/AvaloniaUI/Avalonia/tree/5825bf8c66fba0c11e67c980d8ece6444576bffa) and its desktop, graphics, Fluent and platform libraries | [MIT](licenses/Avalonia-MIT.txt) · [Avalonia third-party notices](licenses/Avalonia-NOTICE.txt) |
| [Inter 3.019](https://github.com/rsms/inter/tree/v3.19) in `Avalonia.Fonts.Inter.dll` | [SIL Open Font License 1.1](licenses/Inter-OFL.txt) |
| [Roboto Light 2.137](https://github.com/googlefonts/roboto) in `Avalonia.Dialogs.dll` | [Apache License 2.0](licenses/Roboto-Apache-2.0.txt) |
| [ANGLE](https://www.nuget.org/packages/Avalonia.Angle.Windows.Natives/2.1.27548.20260419) · `av_libglesv2.dll` | [BSD-style license](licenses/ANGLE-BSD.txt) |
| [.NET Community Toolkit MVVM](https://github.com/CommunityToolkit/dotnet) | [MIT](licenses/CommunityToolkit-MIT.txt) · [notices](licenses/CommunityToolkit-NOTICES.txt) |
| [SkiaSharp and HarfBuzzSharp](https://github.com/mono/SkiaSharp) including Windows native assets | [MIT bindings](licenses/SkiaSharp-HarfBuzzSharp-MIT.txt) · [native and third-party notices](licenses/SkiaSharp-HarfBuzzSharp-NOTICES.txt) |
| [MicroCom.Runtime](https://github.com/kekekeks/MicroCom) | [MIT](licenses/MicroCom-MIT.txt) |
| [Tmds.DBus.Protocol](https://github.com/tmds/Tmds.DBus) | [MIT](licenses/Tmds.DBus-MIT.txt) |
| [Velopack](https://github.com/velopack/velopack/tree/92d6a1c91716729d449034df5c50307dcce39493) library, installer, portable launcher and updater | [MIT](licenses/Velopack-MIT.txt) · [native component notices](licenses/Velopack-native-NOTICES.txt) |

The Inter and Roboto typefaces are embedded in the original Avalonia assemblies. Their copyright lines are in NOTICE. System fallback fonts come from Windows. The application’s controls use vector paths in `src/TentTimer.App/Design/Icons.axaml`.

## Build and test dependencies / 构建与测试

The .NET SDK, Avalonia.BuildServices, Avalonia.Headless, Microsoft.Testing.Platform, its TRX extension, xUnit.net v3 and the `vpk` command-line tool are development dependencies. The Windows distribution includes Velopack's application and packaging components listed above. It excludes the build tools and test harness. Refer to the restored packages for their individual terms. Developer dependencies and packaging tools are pinned in the repository's `Directory.Packages.props` and `.config/dotnet-tools.json`.

## Updating this inventory / 更新清单

1. Publish for `win-x64`. Check `TentTimer.deps.json`, the runtime packs, the generated installer and portable archive. Inspect embedded fonts and native libraries separately.
2. Review each changed component's package, license and notices at the source revision in its NuGet metadata. Record applicable changes in `runtime.json`, this index and `licenses/`. Recheck the Windows runtime terms. Identical license texts shared by multiple packages are stored once.
3. Run `./scripts/Verify-Notices.ps1 -PublishDir <publish-directory>` from the repository root with PowerShell 7. The check compares dependency identities, packaging tool version and shipped notice files. It cannot determine whether artwork permissions or all distribution conditions have been satisfied.
