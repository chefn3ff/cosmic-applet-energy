name := 'cosmic-applet-power-ext'
appid := 'io.github.chefn3ff.cosmic-applet-power'

# Per-user install by default: no sudo, and ~/.local/bin is on the COSMIC
# session PATH. Override with `just prefix=/usr/local install` if ever needed.
prefix := env_var('HOME') / '.local'

bin-dst := prefix / 'bin' / name
desktop-dst := prefix / 'share' / 'applications' / appid + '.desktop'
metainfo-dst := prefix / 'share' / 'metainfo' / appid + '.metainfo.xml'
icons-src := 'resources' / 'icons' / 'hicolor' / 'scalable' / 'apps'
icons-dst := prefix / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps'
symbolic-src := 'resources' / 'icons' / 'hicolor' / 'symbolic' / 'apps' / 'icon-symbolic.svg'
symbolic-dst := prefix / 'share' / 'icons' / 'hicolor' / 'symbolic' / 'apps' / appid + '-symbolic.svg'

# Build the release binary
default: build-release

build-debug *args:
    cargo build --locked {{args}}

build-release *args: (build-debug '--release' args)

test *args:
    cargo test --locked {{args}}

# Formatting check and tests together
check:
    cargo fmt --all -- --check
    cargo test --locked

run *args:
    env RUST_BACKTRACE=full RUST_LOG=debug cargo run --release {{args}}

# Install the release build under {{prefix}}
install:
    install -Dm0755 "target/release/{{name}}" "{{bin-dst}}"
    install -Dm0644 resources/app.desktop "{{desktop-dst}}"
    install -Dm0644 resources/app.metainfo.xml "{{metainfo-dst}}"
    install -Dm0644 "{{icons-src}}/icon.svg" "{{icons-dst}}/{{appid}}.svg"
    install -Dm0644 "{{symbolic-src}}" "{{symbolic-dst}}"

# Remove everything install put in place
uninstall:
    rm -f "{{bin-dst}}" "{{desktop-dst}}" "{{metainfo-dst}}" "{{icons-dst}}/{{appid}}.svg" "{{symbolic-dst}}"

clean:
    cargo clean
