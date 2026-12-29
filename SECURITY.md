# Security policy

## Report a vulnerability

Report it in private at
<https://github.com/biglinux/bigsound/security/advisories/new>, not in a
public issue. Only the maintainers read it.

Say in the report:

- the version of BigSound, the first line of `bigsound doctor`, and the
  distribution;
- the steps that reproduce it;
- what happens and what must happen instead;
- what it reaches: audio, commands, files, permissions or the package.

## Versions that get fixes

Fixes go into the next stable version. Update BigSound before you report: only
the latest stable version is supported.

## What counts

BigSound runs with the permissions of the person who uses it. It has no
service that runs as root and sends nothing over the network. Reports in these
areas matter most:

- a sound file, a SOFA file, an equalizer file or a program's name that makes
  BigSound run a command, write outside its folders or stop the sound service;
- a program recorded, or a recorded voice read, without the person asking;
- a support report that carries data it says it removes;
- the units, the plugins and the install script the package puts in the system.
