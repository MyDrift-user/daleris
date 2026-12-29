# To be read by the other scripts: what this build is called. A nightly one, with its version in DALERIS_NIGHTLY, is an app
# of its own beside the released one. The program's side of it is in crates/integration/src/app.rs.
if ($env:DALERIS_NIGHTLY) {
  $AppName = 'Daleris Nightly'; $AppFile = 'daleris-nightly'; $AppArt = 'assets\nightly'; $AppUserModelId = 'MyDrift.DalerisNightly'
  $UpgradeCode = '3F0B6E52-7C1A-4D0E-9B57-61C2A9D4E8F3'; $SetupId = '7A4E19D6-2B85-4C3F-8E60-D51B9F07C2A4'
} else {
  $AppName = 'Daleris'; $AppFile = 'daleris'; $AppArt = 'assets'; $AppUserModelId = 'MyDrift.Daleris'
  $UpgradeCode = 'A87468C2-85E0-4FB0-9878-BF6064FC3D7F'; $SetupId = 'C88337C0-A5D0-4BB8-834A-B04F834DD3B0'
}
