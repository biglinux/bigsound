/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents

// A switch that follows the saved value. A click sets `checked` itself, ending
// its binding: once the action ends it follows the value again, so a refused
// change goes back.
PlasmaComponents.Switch {
    id: control

    required property PlasmoidItem applet
    property bool value: false

    checked: value

    function follow() { checked = Qt.binding(() => control.value) }

    Connections {
        target: control.applet
        function onBusyChanged() {
            if (!control.applet.busy) control.follow()
        }
    }
}
