#!/bin/sh
# Apps start this instead of a browser. The test reads the address and opens it in its own.
echo "$1" >> /tmp/opened
