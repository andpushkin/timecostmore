import 'package:flutter/material.dart';

import 'src/config_store.dart';
import 'src/ui/app.dart';

void main() => runApp(SieveApp(store: SecureConfigStore()));
