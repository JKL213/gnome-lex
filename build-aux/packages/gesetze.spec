Name: gesetze
Version: %{app_version}
Release: 1%{?dist}
Summary: Deutsche Bundesgesetze lesen und annotieren
License: LGPL-3.0-or-later
Requires: glib2 >= 2.88
Requires: gtk4 >= 4.22
Requires: libadwaita >= 1.9
Requires: libsoup3 >= 3.6

%description
Gesetze zeigt deutsche Bundesgesetze an und unterstützt Anmerkungen
sowie das Lernen mit Karteikarten.

%install
mkdir -p "%{buildroot}"
cp -a "%{stage_dir}/usr" "%{buildroot}/"
%find_lang gesetze

%files -f gesetze.lang
%license %{_datadir}/licenses/gesetze
%{_bindir}/gesetze
%{_datadir}/applications/org.gnomelex.Gesetze.desktop
%{_datadir}/dbus-1/services/org.gnomelex.Gesetze.service
%{_datadir}/glib-2.0/schemas/org.gnomelex.Gesetze.gschema.xml
%{_datadir}/metainfo/org.gnomelex.Gesetze.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/org.gnomelex.Gesetze*.svg
