using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;

namespace Naphtha.Installer
{
    public static class Strings
    {
        public static bool Spanish;

        static string Choice
        {
            get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "ModInstaller", "language.txt"); }
        }

        public static void Recall()
        {
            try { Spanish = File.Exists(Choice) && File.ReadAllText(Choice).Trim() == "es"; }
            catch (IOException) { }
        }

        public static void Remember(bool spanish)
        {
            Spanish = spanish;
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(Choice));
                File.WriteAllText(Choice, spanish ? "es" : "en");
            }
            catch (IOException) { }
        }

        static readonly Dictionary<string, string[]> Texts = new Dictionary<string, string[]>
        {
            { "Title", new[] { "Mod installer", "Instalador del mod" } },
            { "Subtitle", new[] { "Play as your favourite characters.", "Juega con tus personajes favoritos." } },
            { "PortGroup", new[] { "1. Your port", "1. Tu port" } },
            { "Browse", new[] { "Find...", "Buscar..." } },
            { "NoPort", new[] { "No port was found. Press \"Find...\" and pick the folder where yours is installed.",
                                "No se encontró ningún port. Pulsa «Buscar...» y elige la carpeta donde tienes el tuyo." } },
            { "PickPortFolder", new[] { "Pick the folder where your port is installed", "Elige la carpeta donde está instalado tu port" } },
            { "NotAPort", new[] { "That folder does not hold VIctory Bogdy, VIctory Suspect or larp-more-better.",
                                  "En esa carpeta no está VIctory Bogdy, VIctory Suspect ni larp-more-better." } },
            { "StateNotPatched", new[] { "Version {0}. The mod is not installed.", "Versión {0}. El mod no está instalado." } },
            { "StatePatched", new[] { "Version {0}. The mod is installed.", "Versión {0}. El mod está instalado." } },
            { "StateUnreadable", new[] { "The port's files could not be read. Close the port and press \"Detect\".",
                                         "No se pudieron leer los archivos del port. Cierra el port y pulsa «Detectar»." } },
            { "StateOtherVersion", new[] { "Version {0}. The mod is installed, but your launcher plays {1}.\nChoose {2} in the launcher: the characters only work there.",
                                           "Versión {0}. El mod está instalado, pero tu lanzador juega la {1}.\nElige {2} en el lanzador: los personajes solo funcionan ahí." } },
            { "StateSetupPending", new[] { "Version {0}. The mod is installed, but the port still plays its old program.\nOpen the port's launcher, run its setup and play from there.",
                                           "Versión {0}. El mod está instalado, pero el port sigue usando su programa viejo.\nAbre el lanzador del port, haz su preparación y juega desde ahí." } },
            { "StayOnVersion", new[] { "If the launcher brings a newer version of the port, it may start playing that one. Choose {0} again: the characters only work there.",
                                       "Si el lanzador trae una versión más nueva del port, puede empezar a jugar esa. Vuelve a elegir {0}: los personajes solo funcionan ahí." } },
            { "PortChanged", new[] { "Your port changed while this window was open. Look at what it says now and try again.",
                                     "Tu port cambió mientras esta ventana estaba abierta. Mira lo que dice ahora y vuelve a intentarlo." } },
            { "PointIncomplete", new[] { "This restore point is missing files, so it cannot be used. Nothing was changed. Choose another one, or uninstall the mod.",
                                         "A este punto de restauración le faltan archivos y no se puede usar. No se ha cambiado nada. Elige otro o desinstala el mod." } },
            { "FileInUse", new[] { "Another program is using this file:\n{0}\n\nClose it and try again. Nothing was changed.",
                                   "Otro programa está usando este archivo:\n{0}\n\nCiérralo y vuelve a intentarlo. No se ha cambiado nada." } },
            { "ChooseVersion", new[] { "Your launcher is set to play {0}. Choose {1} in it before you play: the characters only work in that version.",
                                       "Tu lanzador va a jugar la {0}. Elige {1} en él antes de jugar: los personajes solo funcionan en esa versión." } },
            { "StateOutdated", new[] { "Version {0}. The mod is installed and there is a newer build of it.", "Versión {0}. El mod está instalado y hay una versión más nueva." } },
            { "StateUpdated", new[] { "Your port was updated to version {0} and the mod has to be put back.",
                                      "Tu port se actualizó a la versión {0} y hay que volver a poner el mod." } },
            { "StateMixed", new[] { "Version {0}. The mod is only partly installed.", "Versión {0}. El mod está instalado a medias." } },
            { "StateUnknown", new[] { "This version of the port is not supported yet. Wait for an update of the mod, or go back to an earlier point with \"Restore\".",
                                      "Esta versión del port todavía no está soportada. Espera a la actualización del mod, o vuelve a un punto anterior con «Restaurar»." } },
            { "Tested", new[] { "Tested in game.", "Probada en el juego." } },
            { "Untested", new[] { "Not tested in game yet.", "Todavía sin probar en el juego." } },
            { "Version", new[] { "Version:", "Versión:" } },
            { "Install", new[] { "Install the mod", "Instalar el mod" } },
            { "Update", new[] { "Update the mod", "Actualizar el mod" } },
            { "Repatch", new[] { "Patch again", "Volver a parchear" } },
            { "Reinstall", new[] { "Install again", "Instalar de nuevo" } },
            { "Why", new[] { "Why does the port have to be patched?", "¿Por qué hay que parchear el port?" } },
            { "WhyText", new[] {
                "The game cannot draw new characters by itself, and the port has no option to add them. The mod teaches the port how to draw them, so the port's program has to be swapped for one that knows how.\n\nYour original is kept in a restore point and you can go back to it at any time. When your port updates, it brings its own program back: open this installer and press \"Patch again\".",
                "El juego no sabe dibujar personajes nuevos por sí solo, y el port no trae una opción para añadirlos. El mod le enseña al port a dibujarlos, y para eso hay que cambiar el programa del port por uno que ya sabe hacerlo.\n\nTu original se guarda en un punto de restauración y puedes volver a él cuando quieras. Cuando tu port se actualice traerá de nuevo su propio programa: abre este instalador y pulsa «Volver a parchear»." } },
            { "ModelsGroup", new[] { "2. Characters", "2. Personajes" } },
            { "ModelsHelp", new[] { "The characters come in a separate download. Get the pack, then pick the file here.",
                                    "Los personajes van en una descarga aparte. Baja el paquete y después elige aquí el archivo." } },
            { "ModelsAt", new[] { "Installed in {0}", "Instalados en {0}" } },
            { "OpenModelsPage", new[] { "Open the download page", "Abrir la página de descarga" } },
            { "InstallPack", new[] { "I already have it: pick the file...", "Ya lo tengo: elegir el archivo..." } },
            { "PickPack", new[] { "Pick the pack you downloaded", "Elige el paquete que descargaste" } },
            { "PickModelsFolder", new[] { "Where should the characters go? They take up to {0}, usually much less.", "¿Dónde guardo los personajes? Ocupan hasta {0}, casi siempre mucho menos." } },
            { "PackUnknown", new[] { "This file is not one of the known packs. It may be a newer one, or it may have been altered. Install it anyway?",
                                     "Este archivo no es uno de los paquetes conocidos. Puede ser uno más nuevo, o puede estar alterado. ¿Instalarlo igualmente?" } },
            { "OtherMenus", new[] { "This mod brings its own menu. It can interfere with other mod menus, including the one some ports ship (VIctory Bogdy and VIctory Suspect have their own, switched on from their launchers): they may answer to the same keys or buttons. If two menus open at once, switch one off or change its keys.", "Este mod trae su propio menú. Puede interferir con otros menús de mods, incluido el que traen algunos ports (VIctory Bogdy y VIctory Suspect tienen el suyo, que se activa desde su lanzador): pueden responder a las mismas teclas o botones. Si se abren dos menús a la vez, desactiva uno o cámbiale las teclas." } },
            { "CardAmd", new[] { "Only for AMD Radeon RX 6000 or newer.", "Solo para AMD Radeon RX 6000 o más nuevas." } },
            { "CardNvidia", new[] { "Only for NVIDIA graphics cards.", "Solo para tarjetas gráficas NVIDIA." } },
            { "CardMissing", new[] { "{0} {1}\n\nThis computer does not seem to have one ({2}), so the game may not open with this port. Install anyway?",
                "{0}: {1}\n\nEste equipo no parece tener una ({2}), así que el juego puede no abrir con este port. ¿Instalar de todos modos?" } },
            { "SetupAgain", new[] { "Open the port's launcher: it will ask to run its setup again. That is expected, because its program changed. It keeps the texture packs you already baked.",
                "Abre el lanzador del port: te pedirá repetir su preparación. Es lo normal, porque su programa cambió. Conserva las texturas que ya tenías preparadas." } },
            { "SlowStart", new[] { "The first start after installing takes long: the port prepares its graphics again, and the game can sit on its first screen for many minutes. Let it finish.",
                "El primer arranque después de instalar tarda mucho: el port vuelve a preparar sus gráficos y el juego puede quedarse muchos minutos en la pantalla inicial. Déjalo terminar." } },
            { "OwnMenuOn", new[] { "{0} has its own mod menu switched on. While it is on, its launcher swaps in a reduced plugin host at every start and this mod's menu loses most of its features.\n\nThe installer will switch it off in the launcher's settings (Mods page) and put it back as it was when you uninstall. Close the launcher first.\n\nSwitch it off and continue?",
                "{0} tiene activado su propio menú de mods. Mientras lo esté, su lanzador pone en cada arranque un cargador de complementos reducido y el menú de este mod pierde casi todas sus funciones.\n\nEl instalador lo apagará en los ajustes del lanzador (página Mods) y lo dejará como estaba al desinstalar. Cierra antes el lanzador.\n\n¿Apagarlo y continuar?" } },
            { "HasKerosene", new[] { "You already have Kerosene here. A copy is saved and it is replaced by the mod's menu; uninstalling puts yours back.", "Ya tienes Kerosene aquí. Se guarda una copia y se sustituye por el menú del mod; al desinstalar vuelve el tuyo." } },
            { "HasPlugins", new[] { "Other mods found here: {0}. They are left as they are. If the game fails, try without them.", "Otros mods que hay aquí: {0}. Se dejan como están. Si el juego falla, prueba sin ellos." } },
            { "Continue", new[] { "Continue?", "¿Continuar?" } },
            { "Detect", new[] { "Detect", "Detectar" } },
            { "NoneDetected", new[] { "No port was found on this PC. Press \"Find...\" and pick the folder where yours is installed.", "No se encontró ningún port en este PC. Pulsa \"Buscar...\" y elige la carpeta donde está instalado el tuyo." } },
            { "DetectedCount", new[] { "Ports found: {0}.", "Ports encontrados: {0}." } },
            { "Donations", new[] { "Donations", "Donaciones" } },
            { "DonateHint", new[] { "The mod is free. Click the photo for my links.", "El mod es gratis. Haz clic en la foto para ver mis enlaces." } },
            { "ProfileRole", new[] { "Wannabe Modder", "Wannabe Modder" } },
            { "Tip", new[] { "Leave a tip on Ko-fi", "Dejar una propina en Ko-fi" } },
            { "Copied", new[] { "Copied", "Copiado" } },
            { "NoPortShort", new[] { "No port found yet", "Todavía no hay ningún port" } },
            { "LoopFree", new[] { "FREE", "GRATIS" } },
            { "LoopRestore", new[] { "RESTORE POINT INCLUDED", "CON PUNTO DE RESTAURACIÓN" } },
            { "NotAPack", new[] { "That file is not a character pack.", "Ese archivo no es un paquete de personajes." } },
            { "PackNeeds", new[] { "This pack needs another one installed first: {0}.\n\nGet it from the download page, install it, and then install this one.", "Este paquete necesita que antes esté instalado otro: {0}.\n\nBájalo de la página de descarga, instálalo y después instala este." } },
            { "NoSpace", new[] { "Not enough room: {0} are needed on {1}.", "No hay espacio: hacen falta {0} en {1}." } },
            { "NeedMod", new[] { "Install the mod first.", "Instala primero el mod." } },
            { "Restore", new[] { "Restore...", "Restaurar..." } },
            { "Uninstall", new[] { "Uninstall", "Desinstalar" } },
            { "Diagnostics", new[] { "Diagnostics", "Diagnóstico" } },
            { "Support", new[] { "Support development", "Apoyar el desarrollo" } },
            { "ChoosePoint", new[] { "Go back to how the port was at:", "Volver a como estaba el port el:" } },
            { "NoPoints", new[] { "There are no restore points yet.", "Todavía no hay puntos de restauración." } },
            { "ConfirmUntested", new[] { "This version has not been tested in game yet. A restore point is saved first, so you can go back. Continue?",
                                         "Esta versión todavía no se ha probado en el juego. Antes se guarda un punto de restauración, así que puedes volver atrás. ¿Continuar?" } },
            { "ConfirmOther", new[] { "Your port is not on version {0}. Installing it puts that version of the port's program in place; if your launcher updates by itself it will undo this. Continue?",
                                      "Tu port no está en la versión {0}. Al instalarla se pone el programa del port de esa versión; si tu lanzador se actualiza solo, lo deshará. ¿Continuar?" } },
            { "ConfirmUninstall", new[] { "Remove the mod and put the port's own program back?", "¿Quitar el mod y devolver al port su propio programa?" } },
            { "InstalledOk", new[] { "Done. Start the game from your port's launcher, as always.", "Listo. Abre el juego desde el lanzador de tu port, como siempre." } },
            { "ModelsOk", new[] { "The characters are installed.", "Los personajes están instalados." } },
            { "RestoredOk", new[] { "The port is back to that point.", "El port ha vuelto a ese punto." } },
            { "AlsoCharacters", new[] { "Also delete the installed characters ({0})?\n\n{1}\n\nChoose No to keep them for a later install.",
                "¿Borrar también los personajes instalados ({0})?\n\n{1}\n\nElige No para conservarlos para otra instalación." } },
            { "UninstalledOk", new[] { "The mod was removed.", "El mod se ha quitado." } },
            { "UninstallMissing", new[] { "The mod was removed, but the port's own program was not found among the restore points. Use your launcher to update or repair the port.",
                                          "El mod se ha quitado, pero no se encontró el programa propio del port entre los puntos de restauración. Usa tu lanzador para actualizar o reparar el port." } },
            { "NothingInstalled", new[] { "The mod is not installed here.", "El mod no está instalado aquí." } },
            { "DiagnosticsSaved", new[] { "The report was saved to:\n{0}", "El informe se guardó en:\n{0}" } },
            { "NoManifest", new[] { "The list of versions could not be read. Check your connection and try again.\n\n{0}",
                                    "No se pudo leer la lista de versiones. Comprueba tu conexión e inténtalo de nuevo.\n\n{0}" } },
            { "GameOpen", new[] { "Close the game first ({0} is running).", "Cierra antes el juego ({0} está abierto)." } },
            { "UpdatePending", new[] { "Your port has an update half done. Open its launcher, let it finish, and come back.",
                                       "Tu port tiene una actualización a medias. Abre su lanzador, deja que termine y vuelve." } },
            { "PortBusy", new[] { "Your port is in use. Close the game and wait for any update to finish.",
                                  "Tu port está en uso. Cierra el juego y espera a que termine cualquier actualización." } },
            { "NeedsCustomBinary", new[] { "This port only starts programs from its own signed list.", "Este port solo arranca los programas de su propia lista firmada." } },
            { "ConfirmCustomBinary", new[] {
                "Your port checks that its program is the one its authors published, and would refuse the mod's.\n\nIt has its own setting to accept other programs (allow_custom_binary in lmb.toml). Switch it on? It turns that check off for this port. You can undo it with \"Restore\".",
                "Tu port comprueba que su programa sea el que publicaron sus autores, y rechazaría el del mod.\n\nTiene su propio ajuste para aceptar otros programas (allow_custom_binary en lmb.toml). ¿Activarlo? Desactiva esa comprobación en este port. Puedes deshacerlo con «Restaurar»." } },
            { "ConfirmRestore", new[] {
                "The port goes back to its program and mod files of that moment. If your port was updated since then, they may not match its other files; in that case use your launcher to update or repair it. Continue?",
                "El port vuelve al programa y a los archivos del mod de ese momento. Si tu port se actualizó después, pueden no coincidir con sus otros archivos; en ese caso usa tu lanzador para actualizarlo o repararlo. ¿Continuar?" } },
            { "BadDownload", new[] { "{0} did not download correctly. Try again.", "{0} no se descargó bien. Inténtalo de nuevo." } },
            { "NoExecutable", new[] { "The port's program was not found in that folder.", "No se encontró el programa del port en esa carpeta." } },
            { "Downloading", new[] { "Downloading {0}...", "Descargando {0}..." } },
            { "Unpacking", new[] { "Unpacking the mod...", "Descomprimiendo el mod..." } },
            { "UnpackingModels", new[] { "Unpacking the characters...", "Descomprimiendo los personajes..." } },
            { "WritingCast", new[] { "Writing the character list...", "Escribiendo la lista de personajes..." } },
            { "SavingRestorePoint", new[] { "Saving a restore point...", "Guardando un punto de restauración..." } },
            { "PointBefore", new[] { "before installing {0}", "antes de instalar la {0}" } },
            { "Copying", new[] { "Copying files...", "Copiando archivos..." } },
            { "Restoring", new[] { "Restoring...", "Restaurando..." } },
            { "Removing", new[] { "Removing the mod...", "Quitando el mod..." } },
            { "Checking", new[] { "Checking...", "Comprobando..." } },
            { "Done", new[] { "Done.", "Listo." } },
            { "Ok", new[] { "OK", "Aceptar" } },
            { "Cancel", new[] { "Cancel", "Cancelar" } },
        };

        public static string Get(string key)
        {
            string[] text;
            return Texts.TryGetValue(key, out text) ? text[Spanish ? 1 : 0] : key;
        }

        public static string Format(string key, params object[] values)
        {
            return string.Format(Get(key), values);
        }
    }
}
