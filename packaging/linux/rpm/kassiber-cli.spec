%global debug_package %{nil}

Name:           kassiber-cli
Version:        %{kassiber_version}
Release:        %{kassiber_release}
Summary:        Local-first Bitcoin accounting CLI
License:        MIT AND Apache-2.0
URL:            https://github.com/bitcoinaustria/kassiber
Source0:        kassiber
Source1:        LICENSE
Source2:        kassiber-proof
Source3:        GOOSE-LICENSE
BuildArch:      %{kassiber_arch}

# The Rust binaries link only glibc and libgcc_s; rpmbuild's automatic ELF
# requirements name both.
Requires:       glibc >= 2.35
Provides:       kassiber-command
Conflicts:      kassiber

%description
Kassiber is a local-first Bitcoin accounting suite. This package contains the
standalone command-line application without desktop dependencies.

%prep

%build

%install
install -Dpm 0755 %{SOURCE0} %{buildroot}%{_bindir}/kassiber
install -Dpm 0755 %{SOURCE2} %{buildroot}%{_bindir}/kassiber-proof
install -Dpm 0644 %{SOURCE1} \
  %{buildroot}%{_licensedir}/%{name}/LICENSE
install -Dpm 0644 %{SOURCE3} %{buildroot}%{_licensedir}/%{name}/GOOSE-LICENSE

%files
%license %{_licensedir}/%{name}/LICENSE
%license %{_licensedir}/%{name}/GOOSE-LICENSE
%{_bindir}/kassiber
%{_bindir}/kassiber-proof

%changelog
* Thu Jan 01 1970 Bitcoin Austria <office@bitcoin-austria.at> - 0-1
- Package the Kassiber CLI release artifact.
