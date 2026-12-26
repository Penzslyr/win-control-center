`Microsoft.Management.Deployment.winmd` describes the interface of Windows Package Manager and
has to lie beside the executable, because Windows reads it to pass calls between the two programs.
It is a copy of the file that ships with App Installer 1.30 and comes from
[winget-cli](https://github.com/microsoft/winget-cli) (MIT License, Copyright (c) Microsoft Corporation).

`src/bindings.rs` was generated from it with `windows-bindgen` 0.61.
