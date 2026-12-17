/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

// A card's icon, title and state, with its main control at the end.
RowLayout {
    id: header

    default property alias controls: trailing.data
    property string iconName
    property color tint: Kirigami.Theme.textColor
    property string title
    property string subtitle

    spacing: Kirigami.Units.largeSpacing

    Rectangle {
        implicitWidth: Kirigami.Units.iconSizes.large
        implicitHeight: implicitWidth
        radius: width / 2
        color: Qt.alpha(header.tint, 0.14)
        Kirigami.Icon {
            anchors.centerIn: parent
            width: Kirigami.Units.iconSizes.smallMedium
            height: width
            source: header.iconName
        }
    }
    ColumnLayout {
        spacing: 0
        Layout.fillWidth: true
        Kirigami.Heading {
            level: 4
            text: header.title
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
        PlasmaComponents.Label {
            text: header.subtitle
            visible: text.length > 0
            opacity: 0.75
            font: Kirigami.Theme.smallFont
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
    RowLayout { id: trailing }
}
