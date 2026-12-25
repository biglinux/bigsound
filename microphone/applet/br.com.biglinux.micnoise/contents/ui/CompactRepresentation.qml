/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import org.kde.plasma.plasmoid
import org.kde.kirigami as Kirigami

// The icon fills the tray's cell, with no button around it to pad it. Plasma's
// own button for the applet, around this one, is what a screen reader reads.
MouseArea {
    id: compact

    required property PlasmoidItem applet
    property bool wasExpanded: false

    acceptedButtons: Qt.LeftButton | Qt.MiddleButton
    hoverEnabled: true
    onPressed: wasExpanded = applet.expanded
    onClicked: mouse => {
        if (mouse.button === Qt.MiddleButton) applet.toggleMicrophone()
        else applet.expanded = !wasExpanded
    }

    Kirigami.Icon {
        anchors.fill: parent
        source: compact.applet.iconName
        active: compact.containsMouse
    }
}
