# To be read by the other scripts here: what this build is called. A nightly one, with its version in DALERIS_NIGHTLY, is an
# app of its own beside the released one. The program's side of it is in crates/integration/src/app.rs.
if [ -n "${DALERIS_NIGHTLY:-}" ]; then
  APP="Daleris Nightly" ID=daleris-nightly ART=assets/nightly
else
  APP=Daleris ID=daleris ART=assets
fi
