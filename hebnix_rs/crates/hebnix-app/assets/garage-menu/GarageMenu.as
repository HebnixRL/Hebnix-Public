package menus
{
   import controls.GarageProductNameListView;
   import controls.PaintListView;
   import flash.display.InteractiveObject;
   import flash.display.MovieClip;
   import flash.display.Sprite;
   import flash.events.Event;
   import flash.events.MouseEvent;
   import flash.text.TextField;
   import flash.utils.clearTimeout;
   import flash.utils.setTimeout;
   import projectx.api.InputTypes;
   import projectx.api.ShellAPI;
   import projectx.constants.InteractionMode;
   import projectx.controls.ModalPopup;
   import projectx.controls.SharedComponentContainer;
   import projectx.core.UIMenu;
   import projectx.core.UIScreen;
   import projectx.core.UIView;
   import projectx.events.ButtonLegendEvent;
   import projectx.managers.SystemIconManager;
   import projectx.events.InteractionEvent;
   import projectx.managers.InteractionManager;
   import projectx.utils.ClassUtils;
   import scaleform.clik.constants.DirectionMode;
   import scaleform.clik.constants.InputValue;
   import scaleform.clik.constants.NavigationCode;
   import scaleform.clik.controls.ListItemRenderer;
   import scaleform.clik.data.DataProvider;
   import scaleform.clik.core.UIComponent;
   import scaleform.clik.events.InputEvent;
   import scaleform.clik.events.ListEvent;
   import scaleform.clik.managers.FocusHandler;
   import scaleform.clik.managers.PopUpManager;
   import scaleform.clik.ui.InputDetails;
   import scaleform.gfx.MouseEventEx;
   import tagame.api.EProductFilterType;
   import tagame.api.Features;
   import tagame.api.Garage;
   import tagame.api.GarageComplex;
   import tagame.api.GarageProductSlots;
   import tagame.api.GarageProductSlotsRow;
   import tagame.api.LoadoutSets;
   import tagame.api.LoadoutSetsLoadoutSets;
   import tagame.api.LocalPlayer;
   import tagame.api.MainMenuSounds;
   import tagame.api.MenuSequence;
   import tagame.api.MenuStack;
   import tagame.api.ProductFilter;
   import tagame.api.Products;
   import tagame.api.SharedSounds;
   import tagame.api.Shell;
   import tagame.api.System;
   import tagame.constants.Controller;
   import tagame.constants.MenuName;
   import tagame.controls.ButtonLegend;
   import tagame.controls.LegendElement;
   import tagame.controls.FilterView;
   import tagame.controls.FilteredProductListView;
   import tagame.controls.OptionsScrollingList;
   import tagame.controls.ProductDetailsView;
   import tagame.controls.ProductFilterView;
   import tagame.controls.ProductItemRenderer;
   import tagame.controls.ProductSlotButton;
   import tagame.core.ITAGameShell;
   import tagame.core.TAGameShellInstance;
   import tagame.data.ButtonLegendData;
   import tagame.data.ProductData;
   import tagame.events.ProductsListEvent;
   import tagame.events.ProductsRefreshedEvent;
   import tagame.managers.ProductManager;
   import tagame.managers.TutorialManager;
   import tagame.menus.MultiConfigurationMenu;
   import tagame.proxy.FakeDataProxy;
   
   public class GarageMenu extends MultiConfigurationMenu
   {
      
      private static var s_stringEquipToTeam:String = LOCTEXT("EquipRightMouse","Equip To Team").toUpperCase();
      
      private static var s_stringEquipToOrange:String = LOCTEXT("EquipOrange","Equip To Orange");
      
      private static var s_stringViewOrange:String = LOCTEXT("ViewOrange","View Orange Car");
      
      private static var s_stringEquipToBlue:String = LOCTEXT("EquipBlue","Equip To Blue");
      
      private static var s_stringViewBlue:String = LOCTEXT("ViewBlue","View Blue Car");
      
      private static var s_stringSwitchPreviewTeam:String = "switchPreviewTeam";
      
      private static var s_stringFavorite:String = LOCTEXT("Favorite","Favorite");
      
      private static var s_stringUnfavorite:String = LOCTEXT("Unfavorite","Unfavorite");
      
      private static var s_stringPreviewReaction:String = LOCTEXT("PreviewReaction","Preview Reaction").toUpperCase();
      
      private static var s_stringCancel:String = LOCTEXT("Cancel","Cancel");
      
      private static var s_stringSelect:String = LOCTEXT("SelectBattleCar","Select a Battle Car","Edition( China )").toUpperCase();
      
      private static var s_stringRandomizePreset:String = LOCTEXT("RandomizePreset","Randomize Preset").toUpperCase();
      
      private static var s_stringRandomizePresetInquiry:String = NSLOCTEXT("ModalPopups","RandomizePresetInquiry","Are you sure you want to randomize this preset?");
      
      private static const GARAGECOMPLEX_VIEW_POSY:Number = 75;
      
      private static const SEARCH_BAR_POSY:int = 31;
      
      private static const SEARCH_BAR_XOFFSET:int = 10;
      
      private static const SLOT_PURCHASE_XOFFSET:int = 375;
      
      private static const SLOT_PURCHASE_YOFFSET:int = 130;
      
      private static const EVENT_RANDOMIZE:String = "EVENT_RANDOMIZE";
      
      public static const EQUIP_ACTION_BOTH:int = 0;
      
      public static const EQUIP_ACTION_TEAM0:int = 1;
      
      public static const EQUIP_ACTION_TEAM1:int = 2;
      
      private static const HBX_ACTION_PICK:int = 99;
      
      private static const HBX_SLOTS:Array = [1,2,3,4,5,14,15];
      
      private static const HBX_STRING_PICK:String = "SHOW TO OTHERS";
      
      private var m_hbxPick:String = "";
      
      private var m_hbxPickSlot:int = -2;
      
      // the mouse has no highlighted item at the bar, so its button picks the next one clicked
      private var m_hbxArmed:Boolean = false;
      
      public var garageContainer:SharedComponentContainer;
      
      public var slotViewContainer:MovieClip;
      
      public var productDetailsMovie:ProductDetailsView;
      
      public var background:MovieClip;
      
      public var filterView:ProductFilterView;
      
      public var cancelWallContainer:SharedComponentContainer;
      
      public var cancelWallTitleField:TextField;
      
      public var cancelWallBackground:MovieClip;
      
      protected var m_shell:ITAGameShell;
      
      protected var m_leftAligned:Boolean = true;
      
      protected var m_lastProductSlotButtonIndex:int = 0;
      
      protected var m_slotRowIndex:int = -1;
      
      protected var m_slotName:String = "";
      
      protected var m_slotViewClassName:String;
      
      protected var m_slotView:UIView;
      
      protected var m_isSplitScreen:Boolean = false;
      
      protected var m_currentPackBaseProductID:int = 0;
      
      protected var m_currentBodyBaseProductID:int = 0;
      
      protected var m_currentEquippedHashID:int = 0;
      
      protected var m_updatePreviewTimeout:uint;
      
      protected var m_selectedSlotProduct:ProductData;
      
      protected var m_rightClickSlotProduct:ProductData;
      
      protected var m_buttonLegend:ButtonLegend;
      
      protected var m_cachedFocus:InteractiveObject;
      
      protected var m_bShouldShowRandomize:Boolean = true;
      
      protected var m_randomizeTimer:uint;
      
      protected var m_presetIndex:int = 0;
      
      protected var m_bHasConfirmedRandomize:Boolean = false;
      
      protected var m_randomizeModalPopup:ModalPopup;
      
      protected var m_bPreviewingReactiveItem:Boolean = false;
      
      protected var m_bSlotButtonsCreated:Boolean = false;
      
      private var m_lastStageWidth:Number = 1120;
      
      private var m_lastStageHeight:Number = 720;
      
      private var m_hideTeamSpecificEquip:Boolean;
      
      private var m_teamDropDown:OptionsScrollingList;
      
      private var m_initCancelWallPosY:Number;
      
      private var m_initialGaragePosX:Number;
      
      private var m_initialSlotPurchasePosX:Number;
      
      private var m_bShouldHideSwitchPreview:Boolean = false;
      
      private var m_bShouldHidePreviewReaction:Boolean = false;
      
      private var m_bButtonLegendShowingPreviewTeam0:Boolean = false;
      
      private var m_bButtonLegendShowingTeamSpecificEquip:Boolean = false;
      
      private var m_bButtonLegendShowingFavorite:Boolean = false;
      
      private var m_tutorialManager:TutorialManager;
      
      private var m_tutorialProductData:ProductData;
      
      private var m_viewCaches:Object = new Object();
      
      private var m_bIsClosing:Boolean = false;
      
      public function GarageMenu()
      {
         super();
         this.m_shell = TAGameShellInstance.get();
         if(this.m_shell != null)
         {
            this.m_tutorialManager = TutorialManager.getInstance();
         }
         if(this.m_shell != null && LocalPlayer.bPrimaryPlayer)
         {
            this.m_buttonLegend = this.m_shell.buttonLegend;
         }
         this.slotViewContainer = this.garageContainer["slotViewContainer"];
         this.productDetailsMovie = this.garageContainer["productDetailsMovie"];
         this.background = this.garageContainer["background"];
         this.filterView = this.garageContainer["filterView"];
         if(this.cancelWallContainer)
         {
            this.cancelWallTitleField = this.cancelWallContainer["titleField"];
            this.cancelWallBackground = this.cancelWallContainer["background"];
            this.cancelWallContainer.visible = false;
            this.cancelWallContainer.alpha = 0;
            this.cancelWallContainer.mouseEnabled = false;
            if(this.cancelWallBackground)
            {
               this.cancelWallBackground.mouseEnabled = false;
            }
         }
         FakeDataProxy.ConditionalInit();
         Garage.init();
         this.productDetailsMovie.bHideQuantity = true;
      }
      
      override public function get width() : Number
      {
         return this.background.x * 2 + this.background.width;
      }
      
      override public function get height() : Number
      {
         return this.background.y + this.background.height + this.productDetailsMovie.height;
      }
      
      override protected function configUI() : void
      {
         super.configUI();
         this.filterView.garageSlotTabs.setHasAllTab(false);
         this.filterView.garageSlotTabs.setUsePluralLabels(false);
         this.filterView.garageSlotTabs.setHideSlotsWithNoProducts(false);
         this.filterView.garageSlotTabs.setExcludedSlotNames([ProductManager.SLOTNAME_PLAYERBANNER,ProductManager.SLOTNAME_PREMIUM_ITEMS,ProductManager.SLOTNAME_PLAYER_AVATAR,ProductManager.SLOTNAME_PLAYER_AVATAR_BORDER,ProductManager.SLOTNAME_ARCHIVE,ProductManager.SLOTNAME_BLUEPRINT,ProductManager.SLOTNAME_GIFT_PACK,ProductManager.SLOTNAME_MUSICSTINGERS]);
         this.filterView.setLayoutDirection(DirectionMode.VERTICAL);
         if(!Features["FilterByColor"])
         {
            this.filterView.setDropdownPositions([9.5,141.5,273.5],[146,146,146]);
         }
      }
      
      override protected function updateControlPosition(param1:String) : void
      {
         super.updateControlPosition(MenuName.GARAGE);
      }
      
      override protected function handleAddedToStage(param1:Event) : void
      {
         super.handleAddedToStage(param1);
         Shell.PushUISoundState("Garage");
         ProductFilter.PushFilterType(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
         ProductFilter.SetPackID(0,EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
         if(this.m_shell != null)
         {
            this.m_shell.hideTaskBar(this.toString());
            this.m_shell.disableMusicControls(this.toString());
         }
         this.productDetailsMovie.setUseFullSeriesView(false);
         Garage.LoadUserLoadout();
         this.updateEquippedPresetIndex();
         this.filterView.setProductFilterType(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
         this.reflowForSplitScreen();
         Garage.ClearPreviewPaint(Garage.PreviewTeam);
         Garage.OnProductsChanged = this.handleOnProductsChanged;
         this.m_currentBodyBaseProductID = ProductManager.getInstance().getProductData(this.getEquippedProductForSlot(ProductManager.SLOT_BODY)).baseProductId;
         this.productDetailsMovie.setProduct(null);
         MainMenuSounds.load();
         LoadoutSetsLoadoutSets.unregisterCallback(this.updateEquippedPresetIndex);
         Garage.registerOnPreviewTeamChanged(this.handleSwitchPreviewTeam);
         if(this.m_buttonLegend)
         {
            this.updateButtonLegend();
         }
      }
      
      override protected function handleRemovedFromStage(param1:Event) : void
      {
         if(LocalPlayer.bPrimaryPlayer && this.m_shell != null)
         {
            this.m_shell.showTaskBar(this.toString());
         }
         var _loc2_:UIScreen = this.m_shell.screenManager.getScreen("PlayerVanityMenu");
         if(_loc2_ == null)
         {
            ProductFilter.PopFilterType(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
            ProductFilter.SetPackID(0,EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
         }
         MainMenuSounds.unload();
         var _loc3_:Boolean = this.m_shell.screenManager.isScreenOpen("ReactivePreviewMenu");
         if(!_loc3_)
         {
            Garage.ClearPreviewProduct();
            Garage.SetSlot(0);
         }
         this.hideTeamDropDown();
         clearTimeout(this.m_updatePreviewTimeout);
         if(this.m_shell != null)
         {
            this.m_shell.enableMusicControls(this.toString());
         }
         Shell.PopUISoundState("Garage");
         if(Boolean(this.m_shell.getIsModalOpen()) && Boolean(this.m_randomizeModalPopup) && this.m_randomizeModalPopup.visible)
         {
            this.m_randomizeModalPopup.close();
         }
         ProductManager.getInstance().clearViewProducts(this);
         super.handleRemovedFromStage(param1);
      }
      
      override protected function addEventListeners() : void
      {
         super.addEventListeners();
         LoadoutSets.RandomizeComplete = this.handleRandomizationComplete;
         LoadoutSetsLoadoutSets.registerOnbEquippedChanged(this.updateEquippedPresetIndex);
         this.addEventListener(ProductsListEvent.PRODUCT_CLICK,this.handleProductInteraction);
         this.addEventListener(ProductsListEvent.PRODUCT_ROLL_OVER,this.handleProductInteraction);
         this.addEventListener(ProductsListEvent.PRODUCT_ROLL_OUT,this.handleProductInteraction);
         if(this.filterView)
         {
            this.filterView.garageSlotTabs.addEventListener(Event.CHANGE,this.handleGarageSlotChanged);
            this.filterView.garageSlotTabs.addEventListener("SlotButtonsCreated",this.handleSlotButtonsCreated);
            this.filterView.addEventListener(FilterView.TOGGLE_FILTERS,this.handleToggleFilters);
            this.filterView.addEventListener(Event.CHANGE,this.updateFilters);
         }
         if(Features["FirstTimeExperience"] && Boolean(this.m_tutorialManager))
         {
            this.m_tutorialManager.addEventListener(TutorialManager.EVENT_TUTORIAL_ACTIVE,this.handleTutorialActive);
         }
         stage.addEventListener(MouseEvent.CLICK,this.handleMouseClick);
         this.addEventListener(Event.ENTER_FRAME,this.hbxMarkPick);
         System.registerOnLocalPlayerCountChanged(this.reflowForSplitScreen);
         Garage.OnProductsChanged = this.handleOnProductsChanged;
         LoadoutSetsLoadoutSets.unregisterCallback(this.updateEquippedPresetIndex);
         Garage.registerOnPreviewTeamChanged(this.handleSwitchPreviewTeam);
         if(this.m_buttonLegend)
         {
            this.m_buttonLegend.addEventListener(ButtonLegendEvent.GO_BACK,this.handleBack);
            this.m_buttonLegend.addEventListener(s_stringSwitchPreviewTeam,this.handleSwitchPreviewTeamButton);
            this.m_buttonLegend.addEventListener(EVENT_RANDOMIZE,this.handleRandomizeButton);
            this.m_buttonLegend.addEventListener("HbxPickButton",this.hbxArm);
         }
         ProductManager.getInstance().addEventListener(ProductsRefreshedEvent.PRODUCTS_REFRESHED,this.handleProductsRefreshed);
         InteractionManager.getInstance().addEventListener(InteractionEvent.INPUT_TYPE_CHANGED,this.handleInputTypeChanged);
      }
      
      override protected function removeEventListeners() : void
      {
         super.removeEventListeners();
         System.unregisterCallback(this.reflowForSplitScreen);
         Garage.OnProductsChanged = null;
         Garage.unregisterCallback(this.handleSwitchPreviewTeam);
         LoadoutSets.RandomizeComplete = null;
         this.removeEventListener(ProductsListEvent.PRODUCT_CLICK,this.handleProductInteraction);
         this.removeEventListener(ProductsListEvent.PRODUCT_ROLL_OVER,this.handleProductInteraction);
         this.removeEventListener(ProductsListEvent.PRODUCT_ROLL_OUT,this.handleProductInteraction);
         if(this.filterView)
         {
            this.filterView.garageSlotTabs.removeEventListener(Event.CHANGE,this.handleGarageSlotChanged);
            this.filterView.garageSlotTabs.removeEventListener("SlotButtonsCreated",this.handleSlotButtonsCreated);
            this.filterView.removeEventListener(FilterView.TOGGLE_FILTERS,this.handleToggleFilters);
            this.filterView.removeEventListener(Event.CHANGE,this.updateFilters);
         }
         stage.removeEventListener(MouseEvent.CLICK,this.handleMouseClick);
         this.removeEventListener(Event.ENTER_FRAME,this.hbxMarkPick);
         if(Features["FirstTimeExperience"] && Boolean(this.m_tutorialManager))
         {
            this.m_tutorialManager.removeEventListener(TutorialManager.EVENT_TUTORIAL_ACTIVE,this.handleTutorialActive);
         }
         if(this.m_buttonLegend)
         {
            this.m_buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,this.handleBack);
            this.m_buttonLegend.removeEventListener(s_stringSwitchPreviewTeam,this.handleSwitchPreviewTeamButton);
            this.m_buttonLegend.removeEventListener(EVENT_RANDOMIZE,this.handleRandomizeButton);
            this.m_buttonLegend.removeEventListener("HbxPickButton",this.hbxArm);
         }
         InteractionManager.getInstance().removeEventListener(InteractionEvent.INPUT_TYPE_CHANGED,this.handleInputTypeChanged);
         ProductManager.getInstance().removeEventListener(ProductsRefreshedEvent.PRODUCTS_REFRESHED,this.handleProductsRefreshed);
      }
      
      override public function onAddedToStack() : void
      {
         super.onAddedToStack();
         if(LocalPlayer.bPrimaryPlayer)
         {
            MenuSequence.PushMenuSequence("Garage","GarageMenu");
         }
      }
      
      override public function onRemovedFromStack() : void
      {
         super.onRemovedFromStack();
         var _loc1_:Boolean = this.m_shell.screenManager.isTopScreen("GarageMenu");
         if(LocalPlayer.bPrimaryPlayer && _loc1_)
         {
            MenuSequence.PopMenuSequence("GarageMenu");
         }
      }
      
      override protected function handleStageResized(param1:Event = null) : void
      {
         super.handleStageResized(param1);
         var _loc2_:Number = UIScreen.ContentStageWidth;
         var _loc3_:Number = UIScreen.ContentStageHeight;
         var _loc4_:Number = _loc2_ - this.m_lastStageWidth;
         var _loc5_:Number = _loc3_ - this.m_lastStageHeight;
         this.m_lastStageWidth = _loc2_;
         this.m_lastStageHeight = _loc3_;
      }
      
      protected function handleGarageSlotChanged(param1:Event) : void
      {
         var _loc4_:int = 0;
         var _loc5_:PaintListView = null;
         var _loc6_:GarageProductNameListView = null;
         var _loc7_:FilteredProductListView = null;
         var _loc2_:int = this.m_slotRowIndex;
         if(_loc2_ == ProductManager.SLOT_BODY)
         {
            this.m_currentBodyBaseProductID = ProductManager.getInstance().getProductData(this.getEquippedProductForSlot(ProductManager.SLOT_BODY)).baseProductId;
         }
         var _loc3_:int = this.filterView.garageSlotTabs.getGarageProductSlotsIndex();
         if(LocalPlayer.bPrimaryPlayer || this.m_bSlotButtonsCreated)
         {
            Garage.SetTabIndex(_loc3_);
         }
         if(this.m_slotName == ProductManager.SLOTNAME_PAINT)
         {
            Garage.ClearPreviewPaint(Garage.PreviewTeam);
         }
         else
         {
            Garage.ClearPreviewProduct();
         }
         clearTimeout(this.m_updatePreviewTimeout);
         this.m_slotRowIndex = _loc3_;
         if(this.m_slotRowIndex >= 0)
         {
            this.m_slotName = GarageProductSlots.GetSlotName(this.m_slotRowIndex);
            ProductManager.getInstance().setCurrentSlot(this.m_slotRowIndex);
            this.setCurrentPack(0);
            _loc4_ = GarageProductSlots.GetSlotIndex(this.m_slotRowIndex);
            Garage.SetSlot(_loc4_);
            this.m_currentEquippedHashID = this.getEquippedProductForSlot(this.m_slotRowIndex);
            this.m_selectedSlotProduct = ProductManager.getInstance().getProductData(this.m_currentEquippedHashID);
            ProductManager.getInstance().setViewProducts(this,[this.m_currentEquippedHashID]);
            this.productDetailsMovie.setProduct(null);
            this.updateTeamSpecificEquip();
            switch(this.m_slotName)
            {
               case ProductManager.SLOTNAME_PAINT:
                  this.filterView.setFiltersDisabled();
                  this.filterView.setProductListView(null);
                  _loc5_ = this.loadSlotView("PaintListViewMovie",true) as PaintListView;
                  _loc5_.paintFinishSelectionView.configForSplitScreen(this.m_isSplitScreen);
                  _loc5_.paintFinishSelectionView.productFilterSlotRowIndex = this.filterView.garageSlotTabs.getProductFilterSlotsIndex();
                  currentFocus = Garage.PreviewTeam == 0 ? _loc5_.bluePrimaryColorPicker : _loc5_.orangePrimaryColorPicker;
                  this.m_selectedSlotProduct = null;
                  break;
               case ProductManager.SLOTNAME_ENGINEAUDIO:
               case ProductManager.SLOTNAME_MUSICSTINGERS:
                  this.filterView.setFiltersDisabled();
                  this.filterView.setProductListView(null);
                  _loc6_ = this.loadSlotView("GarageProductNameListViewMovie",true) as GarageProductNameListView;
                  if(_loc6_)
                  {
                     _loc6_.refreshProducts();
                     _loc6_.rowCount = this.m_isSplitScreen ? 8 : 16;
                     currentFocus = _loc6_.productNameList;
                  }
                  break;
               default:
                  _loc7_ = this.loadSlotView("ProductListViewMovie",true) as FilteredProductListView;
                  if(_loc7_)
                  {
                     _loc7_.rowCount = this.m_isSplitScreen ? 2 : 4;
                     _loc7_.columnCount = 4;
                     _loc7_.tileList.setResetIndexOnFocusChange(false);
                     _loc7_.tileList.setShowFavoriteIndicator(true);
                     _loc7_.tileList.setGamepadArchivingAllowed(false);
                     _loc7_.tileList.setShowArchiveIndicator(true);
                     _loc7_.tileList.setRendererShrinkWhenArchived(this.m_slotName == ProductManager.SLOTNAME_ARCHIVE ? false : true);
                     if(!this.filterView.getIsActive())
                     {
                        currentFocus = _loc7_.tileList;
                     }
                  }
                  this.filterView.setFiltersEnabled();
                  this.filterView.setProductListView(_loc7_);
            }
            this.updateButtonLegend();
            this.checkForFTE();
            this.invalidateList();
         }
      }
      
      protected function handleSlotButtonsCreated() : void
      {
         var _loc1_:int = this.filterView.garageSlotTabs.getGarageProductSlotsIndex();
         this.filterView.garageSlotTabs.setSelectSlotIndx(Garage.TabIndex);
         this.m_bSlotButtonsCreated = true;
         if(!LocalPlayer.bPrimaryPlayer && _loc1_ != Garage.TabIndex)
         {
            this.handleGarageSlotChanged(null);
         }
      }
      
      protected function handleOnProductsChanged() : void
      {
         if(this.m_slotRowIndex >= 0)
         {
            if(this.m_slotView is PaintListView)
            {
               PaintListView(this.m_slotView).paintFinishSelectionView.refreshProducts();
            }
         }
      }
      
      protected function loadSlotView(param1:String, param2:Boolean = false) : UIView
      {
         if(param1 == this.m_slotViewClassName)
         {
            return this.m_slotView;
         }
         this.m_slotViewClassName = param1;
         if(this.m_slotView)
         {
            this.m_slotView.removeFromStage();
         }
         if(this.m_viewCaches[param1])
         {
            this.m_slotView = this.m_viewCaches[param1] as UIView;
            this.slotViewContainer.addChild(this.m_slotView);
            return this.m_slotView;
         }
         var _loc3_:Class = ClassUtils.getClassDefinition(this,this.m_slotViewClassName);
         if(_loc3_)
         {
            this.m_slotView = new _loc3_();
            this.slotViewContainer.addChild(this.m_slotView);
            if(param2)
            {
               this.m_viewCaches[param1] = this.m_slotView;
            }
            return this.m_slotView;
         }
         throw new Error("Could not find class \'" + this.m_slotViewClassName + "\'.");
      }
      
      protected function handleProductInteraction(param1:ProductsListEvent) : void
      {
         var _loc6_:Array = null;
         var _loc2_:int = GarageProductSlots.GetSlotIndex(this.m_slotRowIndex);
         var _loc3_:ProductData = param1.productData;
         var _loc4_:int = ProductManager.getInstance().getCurrentSlot();
         var _loc5_:GarageProductSlotsRow = GarageProductSlots.getRow(this.m_slotRowIndex);
         switch(param1.type)
         {
            case ProductsListEvent.PRODUCT_ROLL_OVER:
               this.m_selectedSlotProduct = _loc3_;
               this.productDetailsMovie.setProduct(null);
               if(Boolean(this.m_rightClickSlotProduct) && this.m_rightClickSlotProduct != this.m_selectedSlotProduct)
               {
                  this.hideTeamDropDown();
               }
               if(Boolean(this.m_selectedSlotProduct) && this.m_selectedSlotProduct.loaded)
               {
                  this.updateTeamSpecificEquip();
                  this.updatePreviewReaction();
                  this.productDetailsMovie.setProduct(this.m_selectedSlotProduct);
                  _loc6_ = [];
                  if(!this.m_hideTeamSpecificEquip && this.m_selectedSlotProduct.unlocked && ShellAPI.inputType == InputTypes.PC)
                  {
                     _loc6_.push({
                        "string":s_stringEquipToTeam,
                        "bShowIcon":true,
                        "gamePadIcon":"GP_A ",
                        "pcIcon":"RMouse"
                     });
                  }
                  if(ShellAPI.inputType == InputTypes.PC && this.hbxCanPick(this.m_selectedSlotProduct))
                  {
                     _loc6_.push({
                        "string":HBX_STRING_PICK,
                        "bShowIcon":true,
                        "gamePadIcon":"GP_Select ",
                        "pcIcon":"MiddleMouse"
                     });
                  }
                  else if(!this.m_bShouldHidePreviewReaction)
                  {
                     _loc6_.push({
                        "string":s_stringPreviewReaction,
                        "bShowIcon":true,
                        "gamePadIcon":"GP_Start ",
                        "pcIcon":"MiddleMouse"
                     });
                  }
                  this.productDetailsMovie.setButtonHint(_loc6_);
                  if(this.m_selectedSlotProduct.slot == _loc2_ || this.m_selectedSlotProduct.slot == -1)
                  {
                     clearTimeout(this.m_updatePreviewTimeout);
                     this.m_updatePreviewTimeout = setTimeout(this.updatePreview,200,_loc2_,this.m_selectedSlotProduct.hashId);
                  }
                  if(ShellAPI.inputType != InputTypes.PC)
                  {
                     this.updateButtonLegend();
                  }
               }
               break;
            case ProductsListEvent.PRODUCT_ROLL_OUT:
               if(!this.filterView.getIsActive() || InteractionManager.getInstance().getInteractionMode() != InteractionMode.BOUND)
               {
                  clearTimeout(this.m_updatePreviewTimeout);
                  this.m_updatePreviewTimeout = setTimeout(this.updatePreview,200,-1,"");
                  this.productDetailsMovie.setProduct(null);
                  this.updateTeamSpecificEquip();
               }
               break;
            case ProductsListEvent.PRODUCT_CLICK:
               if(_loc3_)
               {
                  if(this.m_hbxArmed && this.hbxCanPick(_loc3_))
                  {
                     this.hbxTogglePick(_loc3_);
                     this.hbxArm(null);
                  }
                  else
                  {
                     this.tryEquipProduct(_loc3_);
                     this.updateTeamSpecificEquip();
                  }
               }
         }
      }
      
      protected function updatePreview(param1:int, param2:int) : void
      {
         clearTimeout(this.m_updatePreviewTimeout);
         if(Boolean(param1 >= 0 && this.m_selectedSlotProduct) && Boolean(this.m_selectedSlotProduct.unlocked) && (param2 != 0 || GarageProductSlots.GetbCanUnequip(this.m_slotRowIndex) || param2 == 0 && this.m_slotName == "ENGINEAUDIO"))
         {
            Garage.SetPreviewProduct(param1,param2);
            MainMenuSounds.playSound("GARAGE_PREVIEW_" + this.m_slotName);
         }
         else
         {
            Garage.ClearPreviewProduct();
         }
      }
      
      protected function tryEquipProduct(param1:ProductData, param2:int = 0) : void
      {
         var _loc3_:int = 0;
         if(param1)
         {
            _loc3_ = GarageProductSlots.GetSlotIndex(this.m_slotRowIndex);
            if(param1.unlocked && param1.loaded)
            {
               if(param1.isPack)
               {
                  this.setCurrentPack(param1.hashId,param1.baseProductId);
                  this.updateList();
                  (this.m_slotView as FilteredProductListView).refreshProducts();
               }
               else
               {
                  if(!this.isProductAlreadyEquipped(param1,param2))
                  {
                     this.equipProduct(_loc3_,param1,param2);
                  }
                  this.checkForFTE();
               }
            }
         }
      }
      
      protected function isProductAlreadyEquipped(param1:ProductData, param2:int) : Boolean
      {
         switch(param2)
         {
            case EQUIP_ACTION_BOTH:
               return param1.hashId == GarageProductSlots.GetEquippedHashID0(this.m_slotRowIndex) && param1.hashId == GarageProductSlots.GetEquippedHashID1(this.m_slotRowIndex);
            case EQUIP_ACTION_TEAM0:
               return param1.hashId == GarageProductSlots.GetEquippedHashID0(this.m_slotRowIndex);
            case EQUIP_ACTION_TEAM1:
               return param1.hashId == GarageProductSlots.GetEquippedHashID1(this.m_slotRowIndex);
            default:
               return false;
         }
      }
      
      protected function handleFavoritedToggle(param1:ProductData) : void
      {
         if(Boolean(param1) && (ProductManager.getInstance().getCanBeFavorited(param1.hashId) || param1.isFavorited))
         {
            param1.setIsFavorited(!param1.isFavorited);
            MainMenuSounds.playSound(param1.isFavorited ? MainMenuSounds.GARAGE_UNFAVORITE : MainMenuSounds.GARAGE_FAVORITE);
            this.updateButtonLegend();
         }
      }
      
      protected function equipProduct(param1:int, param2:ProductData, param3:int = 0) : void
      {
         clearTimeout(this.m_updatePreviewTimeout);
         Garage.EquipProduct(param1,param2.hashId,param3);
         MainMenuSounds.stopSound(MainMenuSounds.GARAGE_EQUIP_RICKMORTY);
         this.m_currentEquippedHashID = param2.hashId;
         ProductManager.getInstance().setViewProducts(this,[this.m_currentEquippedHashID]);
         ProductManager.getInstance().playEquipSound(param2.baseProductId,param2.slot);
      }
      
      override protected function handleInputTypeChanged(param1:InteractionEvent = null) : void
      {
         if(InteractionManager.getInstance().getInteractionMode() == InteractionMode.BOUND && UIMenu.getActiveMenu() == this && !this.m_shell.getIsModalOpen())
         {
            invalidateFocus();
         }
      }
      
      override protected function handleInput(param1:InputEvent) : void
      {
         if(param1.isDefaultPrevented())
         {
            return;
         }
         this.hideTeamDropDown();
         var _loc2_:InputDetails = param1.details;
         var _loc3_:Boolean = _loc2_.value != InputValue.KEY_UP;
         switch(_loc2_.navEquivalent)
         {
            case NavigationCode.GAMEPAD_L2:
               if(Boolean(_loc2_.value == InputValue.KEY_DOWN) && Boolean(this.m_selectedSlotProduct) && !this.m_hideTeamSpecificEquip)
               {
                  this.tryEquipProduct(this.m_selectedSlotProduct,EQUIP_ACTION_TEAM0);
                  if("refreshProductData" in this.m_slotView)
                  {
                     this.m_slotView["refreshProductData"]();
                  }
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_R2:
               if(Boolean(_loc2_.value == InputValue.KEY_DOWN) && Boolean(this.m_selectedSlotProduct) && !this.m_hideTeamSpecificEquip)
               {
                  this.tryEquipProduct(this.m_selectedSlotProduct,EQUIP_ACTION_TEAM1);
                  if("refreshProductData" in this.m_slotView)
                  {
                     this.m_slotView["refreshProductData"]();
                  }
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_L3:
               if(!this.m_bShouldHideSwitchPreview && _loc2_.value == InputValue.KEY_DOWN)
               {
                  MenuStack.ButtonTriggered("switchPreviewTeamButton");
                  this.switchPreviewTeam();
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_R3:
               if(_loc2_.value == InputValue.KEY_DOWN)
               {
                  this.handleFavoritedToggle(this.m_selectedSlotProduct);
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_BACK:
               if(_loc2_.value == InputValue.KEY_DOWN && this.hbxCanPick(this.m_selectedSlotProduct))
               {
                  this.hbxTogglePick(this.m_selectedSlotProduct);
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_X:
               if(!_loc3_ && this.m_bShouldShowRandomize)
               {
                  MenuStack.ButtonTriggered("randomizePresetButton");
                  this.randomizePreset();
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_START:
               if(!this.m_bShouldHidePreviewReaction && _loc2_.value == InputValue.KEY_DOWN)
               {
                  this.handlePreviewReaction();
                  param1.handled = true;
               }
               break;
            case NavigationCode.GAMEPAD_B:
            case NavigationCode.ESCAPE:
               if(!_loc3_)
               {
                  this.handleBack(null);
                  param1.handled = true;
               }
               break;
            default:
               super.handleInput(param1);
         }
      }
      
      protected function handleBack(param1:ButtonLegendEvent) : void
      {
         if(!bTranstionInComplete)
         {
            return;
         }
         var _loc2_:Boolean = this.leavePackView();
         if(LocalPlayer.bPrimaryPlayer || _loc2_)
         {
            SharedSounds.playSound(SharedSounds.CANCEL);
         }
         if(!_loc2_)
         {
            this.close();
         }
      }
      
      public function leavePackView() : Boolean
      {
         if(ProductManager.getInstance().getCurrentPackID() != 0)
         {
            this.setCurrentPack(0);
            this.updateList();
            (this.m_slotView as FilteredProductListView).refreshProducts();
            return true;
         }
         return false;
      }
      
      override public function close(param1:Boolean = true) : void
      {
         Garage.ResetAllLocalPlayerTabIndexes();
         if(LocalPlayer.bPrimaryPlayer)
         {
            this.m_bIsClosing = true;
            System.SetSharedUIState("");
            super.close(param1);
         }
      }
      
      protected function reflowForSplitScreen() : void
      {
         var _loc1_:int = System.LocalPlayerCount;
         this.m_isSplitScreen = _loc1_ > 1;
         this.background.height = this.m_isSplitScreen ? 362 : 582;
         this.productDetailsMovie.setInitPosX(this.m_isSplitScreen ? 8 : 434);
         this.productDetailsMovie.setInitPosY(this.m_isSplitScreen ? 348 : 52);
         this.productDetailsMovie.scaleX = this.productDetailsMovie.scaleY = this.m_isSplitScreen ? 0.9 : 1;
         this.updateGarageViews();
      }
      
      protected function updateGarageViews() : void
      {
         switch(this.m_slotViewClassName)
         {
            case "PaintListViewMovie":
               (this.m_slotView as PaintListView).paintFinishSelectionView.configForSplitScreen(this.m_isSplitScreen);
               break;
            case "ProductListViewMovie":
               (this.m_slotView as FilteredProductListView).rowCount = this.m_isSplitScreen ? 2 : 4;
               break;
            case "ProductNameListViewMovie":
               (this.m_slotView as GarageProductNameListView).rowCount = this.m_isSplitScreen ? 8 : 16;
         }
      }
      
      protected function getEquippedProductForSlot(param1:int) : int
      {
         return Garage.PreviewTeam == 0 ? GarageProductSlots.GetEquippedHashID0(param1) : GarageProductSlots.GetEquippedHashID1(param1);
      }
      
      protected function shouldHideTeamSpecificEquip() : Boolean
      {
         return ShellAPI.inputType == InputTypes.GamepadNNXSingle || !Garage.AllowTeamSpecificEquip(this.m_selectedSlotProduct ? this.m_selectedSlotProduct.slot : -1,this.m_selectedSlotProduct ? this.m_selectedSlotProduct.hashId : 0) || this.m_selectedSlotProduct && !this.m_selectedSlotProduct.unlocked || this.m_slotName == "PAINTFINISH";
      }
      
      protected function updateTeamSpecificEquip() : void
      {
         var _loc1_:Boolean = this.shouldHideTeamSpecificEquip();
         if(_loc1_ != this.m_hideTeamSpecificEquip)
         {
            this.m_hideTeamSpecificEquip = _loc1_;
            this.updateButtonLegend();
         }
      }
      
      protected function shouldHidePreviewReaction() : Boolean
      {
         return !this.m_selectedSlotProduct || !this.m_selectedSlotProduct.hasReactivePreview || !LocalPlayer.bPrimaryPlayer;
      }
      
      protected function updatePreviewReaction() : void
      {
         var _loc1_:Boolean = this.shouldHidePreviewReaction();
         if(_loc1_ != this.m_bShouldHidePreviewReaction)
         {
            this.m_bShouldHidePreviewReaction = _loc1_;
         }
      }
      
      protected function updateButtonLegend() : void
      {
         var _loc1_:Boolean = false;
         var _loc2_:Boolean = false;
         var _loc3_:Boolean = false;
         var _loc4_:String = null;
         if(this.m_bIsClosing)
         {
            return;
         }
         if(this.m_buttonLegend)
         {
            _loc1_ = Boolean(this.m_slotView) && !(this.m_slotView is PaintListView);
            _loc2_ = false;
            _loc3_ = false;
            if(this.m_selectedSlotProduct)
            {
               _loc2_ = !this.shouldHideTeamSpecificEquip() && Boolean(this.m_selectedSlotProduct) && !this.m_selectedSlotProduct.isPack;
               _loc3_ = Boolean(this.m_selectedSlotProduct) && ProductManager.getInstance().getCanBeFavorited(this.m_selectedSlotProduct.hashId);
            }
            if(this.m_bShouldShowRandomize)
            {
               this.m_buttonLegend.addElements([new ButtonLegendData(s_stringRandomizePreset,Controller.X,EVENT_RANDOMIZE,"",null,"randomizePresetButton")]);
            }
            else
            {
               this.m_buttonLegend.removeElementByGamepadMarkup(Controller.X);
            }
            if(_loc1_)
            {
               _loc4_ = Garage.PreviewTeam == 0 ? s_stringViewOrange.toUpperCase() : s_stringViewBlue.toUpperCase();
               this.m_buttonLegend.addElements([new ButtonLegendData(_loc4_,Controller.LThumb,s_stringSwitchPreviewTeam,"",null,"switchPreviewTeamButton")]);
            }
            else
            {
               this.m_buttonLegend.removeElementByGamepadMarkup(Controller.LThumb);
            }
            if(_loc2_)
            {
               this.m_buttonLegend.addElements([new ButtonLegendData(s_stringEquipToBlue.toUpperCase(),Controller.LT),new ButtonLegendData(s_stringEquipToOrange.toUpperCase(),Controller.RT)]);
            }
            else
            {
               this.m_buttonLegend.removeElementByGamepadMarkup(Controller.LT);
               this.m_buttonLegend.removeElementByGamepadMarkup(Controller.RT);
            }
            if(_loc3_)
            {
               _loc4_ = (this.m_selectedSlotProduct.isFavorited ? s_stringUnfavorite : s_stringFavorite).toUpperCase();
               this.m_buttonLegend.addElements([new ButtonLegendData(_loc4_,Controller.RThumb)]);
            }
            else
            {
               this.m_buttonLegend.removeElementByGamepadMarkup(Controller.RThumb);
            }
            if(ShellAPI.inputType != InputTypes.PC && this.hbxCanPick(this.m_selectedSlotProduct))
            {
               this.m_buttonLegend.addElements([new ButtonLegendData(HBX_STRING_PICK,Controller.Menu)]);
            }
            else
            {
               this.m_buttonLegend.removeElementByGamepadMarkup(Controller.Menu);
            }
            this.hbxMouseButton();
         }
      }
      
      protected function handlePreviewReaction() : void
      {
         if(Boolean(this.m_selectedSlotProduct) && Boolean(this.m_selectedSlotProduct.isReactive) && this.m_slotView is FilteredProductListView)
         {
            this.m_bPreviewingReactiveItem = true;
            LoadoutSets.FinishRandomization();
            this.m_shell.screenManager.openScreen("ReactivePreviewMenu","",-1,{
               "productData":this.m_selectedSlotProduct,
               "prevSharedUIState":System.SharedUIState
            });
            if(LocalPlayer.bPrimaryPlayer)
            {
               System.SetSharedUIState("");
            }
         }
      }
      
      protected function handleSwitchPreviewTeamButton(param1:Event) : void
      {
         this.switchPreviewTeam();
      }
      
      protected function handleSwitchPreviewTeam() : void
      {
         this.updateButtonLegend();
      }
      
      protected function switchPreviewTeam() : void
      {
         MainMenuSounds.playSound(MainMenuSounds.GARAGE_SWITCHTEAM);
         Garage.SetPreviewTeam(Garage.PreviewTeam == 1 ? 0 : 1);
      }
      
      protected function handleRandomizeButton(param1:Event) : void
      {
         this.randomizePreset();
      }
      
      protected function randomizePreset() : void
      {
         if(this.m_bHasConfirmedRandomize)
         {
            this.handleRandomizePreset();
         }
         else
         {
            this.m_randomizeModalPopup = this.m_shell.openModalPopup(s_stringRandomizePreset,s_stringRandomizePresetInquiry,[{
               "label":LOCTEXT("Yes","Yes"),
               "callback":this.handleRandomizePreset
            },{"label":LOCTEXT("No","No")}]);
         }
      }
      
      protected function handleRandomizePreset() : void
      {
         this.m_bHasConfirmedRandomize = true;
         LoadoutSets.RandomizePreset(this.m_presetIndex);
         MainMenuSounds.playSound(MainMenuSounds.GARAGE_EQUIP_BODY);
         this.m_bShouldShowRandomize = false;
         this.updateButtonLegend();
         var _loc1_:PaintListView = this.m_slotView as PaintListView;
         if(_loc1_)
         {
            _loc1_.closeDropdowns();
         }
      }
      
      protected function updateEquippedPresetIndex() : void
      {
         var _loc1_:int = LoadoutSetsLoadoutSets.getRowCount();
         var _loc2_:int = 0;
         while(_loc2_ < _loc1_)
         {
            if(LoadoutSetsLoadoutSets.GetbEquipped(_loc2_))
            {
               this.m_presetIndex = _loc2_;
               break;
            }
            _loc2_++;
         }
      }
      
      protected function allowRandomize() : void
      {
         this.m_bShouldShowRandomize = true;
         this.updateButtonLegend();
         this.refreshEquipped();
      }
      
      protected function handleMouseClick(param1:MouseEvent) : void
      {
         var _loc5_:* = undefined;
         var _loc6_:Class = null;
         var _loc2_:MouseEventEx = param1 as MouseEventEx;
         var _loc3_:ListItemRenderer = param1.target as ListItemRenderer;
         var _loc4_:ProductData = _loc3_ ? ProductManager.getInstance().getProductData(int(_loc3_.data)) : null;
         if(this.m_teamDropDown)
         {
            this.hideTeamDropDown();
         }
         else if(Boolean(!this.m_hideTeamSpecificEquip && _loc3_ != null && this.contains(_loc3_) && _loc2_ && _loc2_.buttonIdx == MouseEventEx.RIGHT_BUTTON && _loc4_) && Boolean(!_loc4_.isPack) && _loc4_.unlocked)
         {
            this.m_rightClickSlotProduct = _loc4_;
            _loc5_ = "OptionsScrollingListMovie";
            _loc6_ = ClassUtils.getClassDefinition(this,_loc5_);
            this.m_teamDropDown = new _loc6_();
            this.m_teamDropDown.itemRendererName = "OptionsListItemRendererMovie";
            this.m_teamDropDown.addEventListener(ListEvent.ITEM_CLICK,this.handleTeamDropDownClick);
            this.m_teamDropDown.dataProvider = new DataProvider([s_stringEquipToBlue,s_stringEquipToOrange]);
            this.m_teamDropDown.rowCount = 2;
            PopUpManager.show(this.m_teamDropDown,mouseX,mouseY,parent,true);
         }
         if(_loc2_ && _loc2_.buttonIdx == MouseEventEx.MIDDLE_BUTTON && _loc3_ != null && this.contains(_loc3_) && this.hbxCanPick(_loc4_))
         {
            this.hbxTogglePick(_loc4_);
         }
         else if(!this.m_bShouldHidePreviewReaction && _loc2_.buttonIdx == MouseEventEx.MIDDLE_BUTTON)
         {
            this.handlePreviewReaction();
         }
      }
      
      private function hbxArm(param1:*) : void
      {
         this.m_hbxArmed = param1 != null && !this.m_hbxArmed;
         this.updateButtonLegend();
      }
      
      private function hbxMouseButton() : void
      {
         if(ShellAPI.inputType != InputTypes.PC || !(this.m_slotView is FilteredProductListView) || HBX_SLOTS.indexOf(GarageProductSlots.GetSlotIndex(this.m_slotRowIndex)) < 0)
         {
            this.m_hbxArmed = false;
            this.m_buttonLegend.removeElementByGamepadMarkup("MiddleMouse");
            return;
         }
         this.m_buttonLegend.addElements([new ButtonLegendData("MiddleMouse  " + (this.m_hbxArmed ? "NOW CLICK AN ITEM" : HBX_STRING_PICK),"MiddleMouse","HbxPickButton")]);
         // as HOST LAN in the workshop menu: the label's markup becomes the mouse icon
         var _loc1_:int = 0;
         while(_loc1_ < this.m_buttonLegend.numElements)
         {
            var _loc2_:LegendElement = this.m_buttonLegend.getElement(_loc1_);
            var _loc3_:int = 0;
            while(_loc2_ != null && _loc3_ < _loc2_.numChildren)
            {
               var _loc4_:UIComponent = _loc2_.getChildAt(_loc3_) as UIComponent;
               if(_loc4_ != null && Object(_loc4_).hasOwnProperty("textField"))
               {
                  SystemIconManager.replaceMarkupWithIcons(Object(_loc4_).textField,1.4,-2);
               }
               _loc3_++;
            }
            _loc1_++;
         }
      }
      
      private function hbxCanPick(param1:ProductData) : Boolean
      {
         return param1 != null && param1.loaded && param1.unlocked && !param1.isPack && LocalPlayer.bPrimaryPlayer && HBX_SLOTS.indexOf(param1.slot) >= 0;
      }
      
      private function hbxTogglePick(param1:ProductData) : void
      {
         Garage.EquipProduct(param1.slot,param1.hashId,HBX_ACTION_PICK);
         this.m_hbxPickSlot = -2;
      }
      
      private function hbxMarkPick(param1:Event) : void
      {
         var _loc2_:FilteredProductListView = this.m_slotView as FilteredProductListView;
         if(_loc2_ == null || _loc2_.tileList == null)
         {
            return;
         }
         var _loc3_:int = GarageProductSlots.GetSlotIndex(this.m_slotRowIndex);
         if(_loc3_ != this.m_hbxPickSlot)
         {
            this.m_hbxPickSlot = _loc3_;
            this.m_hbxPick = HBX_SLOTS.indexOf(_loc3_) < 0 ? "" : String(Shell.GetKeyForAction("HebnixPick." + _loc3_,false));
         }
         var _loc4_:int = 0;
         var _loc5_:MovieClip = _loc2_.tileList.getRendererAt(0) as MovieClip;
         while(_loc5_ != null)
         {
            this.hbxSetMark(_loc5_,this.m_hbxPick != "" && _loc5_["data"] != null && String(int(_loc5_["data"])) == this.m_hbxPick);
            _loc5_ = _loc2_.tileList.getRendererAt(++_loc4_) as MovieClip;
         }
      }
      
      private function hbxSetMark(param1:MovieClip, param2:Boolean) : void
      {
         var _loc3_:Sprite = param1.getChildByName("hbxPick") as Sprite;
         if(_loc3_ == null)
         {
            if(!param2)
            {
               return;
            }
            _loc3_ = new Sprite();
            _loc3_.name = "hbxPick";
            _loc3_.mouseEnabled = false;
            _loc3_.mouseChildren = false;
            _loc3_.graphics.beginFill(44783);
            _loc3_.graphics.drawCircle(0,0,10);
            _loc3_.graphics.endFill();
            _loc3_.graphics.beginFill(16777215);
            _loc3_.graphics.moveTo(-7,0);
            _loc3_.graphics.curveTo(0,-8,7,0);
            _loc3_.graphics.curveTo(0,8,-7,0);
            _loc3_.graphics.endFill();
            _loc3_.graphics.beginFill(44783);
            _loc3_.graphics.drawCircle(0,0,2.2);
            _loc3_.graphics.endFill();
            _loc3_.x = 14;
            _loc3_.y = 36;
            param1.addChild(_loc3_);
         }
         _loc3_.visible = param2;
      }
      
      protected function hideTeamDropDown() : void
      {
         this.m_rightClickSlotProduct = null;
         if(this.m_teamDropDown)
         {
            this.m_teamDropDown.parent.removeChild(this.m_teamDropDown);
            this.m_teamDropDown = null;
         }
      }
      
      protected function handleTeamDropDownClick(param1:ListEvent) : void
      {
         if(this.m_rightClickSlotProduct)
         {
            this.equipProduct(GarageProductSlots.GetSlotIndex(this.m_slotRowIndex),this.m_rightClickSlotProduct,param1.index == 0 ? EQUIP_ACTION_TEAM0 : EQUIP_ACTION_TEAM1);
            if("refreshProductData" in this.m_slotView)
            {
               this.m_slotView["refreshProductData"]();
            }
         }
         this.hideTeamDropDown();
      }
      
      protected function closeFilter() : void
      {
         if(UIMenu.getActiveMenu() == this && this.m_slotView is FilteredProductListView)
         {
            FocusHandler.getInstance().setFocus(FilteredProductListView(this.m_slotView).tileList);
         }
         this.filterView.setInactive();
      }
      
      protected function handleToggleFilters(param1:Event = null) : void
      {
         if(this.filterView.getIsActive())
         {
            currentFocus = this.filterView.tfSearch;
            this.closeFilter();
         }
         else
         {
            this.m_cachedFocus = currentFocus;
            this.filterView.setActive();
            currentFocus = this.filterView.tfSearch;
         }
      }
      
      protected function updateFilters() : void
      {
         this.invalidateList();
      }
      
      protected function handleProductsRefreshed(param1:Event) : void
      {
         this.invalidateList();
      }
      
      protected function invalidateList() : void
      {
         this.addEventListener(Event.ENTER_FRAME,this.validateList);
         this.addEventListener(Event.RENDER,this.validateList);
      }
      
      protected function validateList() : void
      {
         this.removeEventListener(Event.ENTER_FRAME,this.validateList);
         this.removeEventListener(Event.RENDER,this.validateList);
         this.updateList();
      }
      
      protected function updateList() : void
      {
         var _loc3_:Array = null;
         var _loc4_:int = 0;
         var _loc5_:int = 0;
         var _loc6_:Boolean = false;
         var _loc7_:int = 0;
         var _loc8_:int = 0;
         var _loc9_:int = 0;
         var _loc10_:int = 0;
         var _loc11_:int = 0;
         var _loc12_:int = 0;
         var _loc13_:int = 0;
         var _loc14_:int = 0;
         var _loc15_:ProductData = null;
         var _loc1_:Object = this.m_slotView is GarageProductNameListView ? this.m_slotView as GarageProductNameListView : this.m_slotView as FilteredProductListView;
         var _loc2_:PaintListView = this.m_slotView as PaintListView;
         if(_loc1_)
         {
            _loc3_ = ProductFilter.FilterProducts(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
            _loc4_ = ProductManager.getInstance().getCurrentSlot();
            _loc5_ = GarageProductSlots.GetSlotIndex(_loc4_);
            _loc6_ = GarageProductSlots.GetbCanUnequip(_loc4_);
            _loc7_ = ProductManager.getInstance().getCurrentPackID();
            if(_loc6_ && _loc7_ == 0 && (_loc3_.length == 1 && this.m_slotName == "ENGINEAUDIO") == false)
            {
               _loc3_.unshift("0");
            }
            _loc8_ = int(_loc3_.length);
            if(_loc1_ is FilteredProductListView)
            {
               if(Boolean(this.m_tutorialManager) && Boolean(this.m_tutorialManager.getIsTutorialCheckpointActive(TutorialManager.TUTORIAL_CUSTOMIZATION)) && this.m_tutorialManager.getSubCheckpoint() == TutorialManager.TUTORIAL_SCP_GARAGE_SLOTTAB)
               {
                  _loc1_.tileList.addEventListener("DataRefreshed",this.handleListDataRefresh,false,0,true);
               }
               _loc1_.tileList.dataProvider = new DataProvider(_loc3_);
            }
            else if(_loc1_ is GarageProductNameListView)
            {
               _loc1_.productNameList.dataProvider = new DataProvider(_loc3_);
            }
            ProductManager.getInstance().clearArchivedSelection();
            _loc9_ = GarageProductSlots.GetEquippedHashID0(_loc4_);
            _loc10_ = GarageProductSlots.GetEquippedHashID1(_loc4_);
            _loc11_ = Garage.PreviewTeam == 0 ? _loc9_ : _loc10_;
            _loc12_ = GarageProductSlots.GetEquippedPack(_loc4_);
            _loc13_ = 0;
            _loc14_ = 0;
            while(_loc14_ < _loc8_)
            {
               if(_loc3_[_loc14_] == _loc11_)
               {
                  _loc13_ = _loc14_;
                  break;
               }
               if(_loc12_ != 0 && _loc3_[_loc14_] == _loc12_)
               {
                  _loc13_ = _loc14_;
                  break;
               }
               _loc14_++;
            }
            if(_loc1_ is FilteredProductListView)
            {
               _loc1_.tileList.selectedIndex = _loc13_;
               (_loc1_ as FilteredProductListView).refreshProducts();
            }
            else if(_loc1_ is GarageProductNameListView)
            {
               _loc1_.productNameList.selectedIndex = _loc13_;
            }
            _loc15_ = ProductManager.getInstance().getProductData(_loc11_);
            _loc15_.refreshData();
         }
         else if(_loc2_)
         {
            _loc3_ = ProductFilter.FilterProducts(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
            _loc2_.paintFinishSelectionView.setFilteredProducts(_loc3_);
         }
      }
      
      protected function refreshEquipped() : void
      {
         var _loc2_:Array = null;
         var _loc3_:int = 0;
         var _loc4_:int = 0;
         var _loc5_:int = 0;
         var _loc6_:int = 0;
         var _loc7_:int = 0;
         var _loc8_:int = 0;
         var _loc9_:int = 0;
         var _loc10_:int = 0;
         var _loc1_:Object = this.m_slotView is GarageProductNameListView ? this.m_slotView as GarageProductNameListView : this.m_slotView as FilteredProductListView;
         if(_loc1_)
         {
            _loc2_ = ProductFilter.FilterProducts(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
            _loc3_ = ProductManager.getInstance().getCurrentSlot();
            _loc4_ = int(_loc2_.length);
            _loc5_ = GarageProductSlots.GetEquippedHashID0(_loc3_);
            _loc6_ = GarageProductSlots.GetEquippedHashID1(_loc3_);
            _loc7_ = Garage.PreviewTeam == 0 ? _loc5_ : _loc6_;
            _loc8_ = GarageProductSlots.GetEquippedPack(_loc3_);
            _loc9_ = 0;
            _loc10_ = 0;
            while(_loc10_ < _loc4_)
            {
               if(_loc2_[_loc10_] == _loc7_)
               {
                  _loc9_ = _loc10_;
                  break;
               }
               if(_loc8_ != 0 && _loc2_[_loc10_] == _loc8_)
               {
                  _loc9_ = _loc10_;
                  break;
               }
               _loc10_++;
            }
            if(_loc1_ is FilteredProductListView)
            {
               _loc1_.tileList.selectedIndex = _loc9_;
               if(_loc1_.tileList.dataProvider.length > 0)
               {
                  (_loc1_ as FilteredProductListView).refreshProductData();
               }
            }
            else if(_loc1_ is GarageProductNameListView)
            {
               _loc1_.productNameList.selectedIndex = _loc9_;
               if(_loc1_.productNameList.dataProvider.length > 0)
               {
                  (_loc1_ as GarageProductNameListView).refreshProductData();
               }
            }
         }
      }
      
      protected function setCurrentPack(param1:int, param2:int = 0) : void
      {
         ProductManager.getInstance().setCurrentPackID(param1);
         this.m_currentPackBaseProductID = param2;
      }
      
      protected function createBackControls(param1:Function = null) : void
      {
         if(this.m_buttonLegend)
         {
            this.m_buttonLegend.addEventListener(ButtonLegendEvent.GO_BACK,param1,false,1,true);
         }
      }
      
      protected function backLockedSlotHandle(param1:ButtonLegendEvent = null) : void
      {
         GarageComplex.GoToState_CarSelect();
         if(this.m_buttonLegend)
         {
            this.m_buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,this.backLockedSlotHandle);
         }
         if(param1)
         {
            param1.stopImmediatePropagation();
         }
      }
      
      protected function backRowEditHandle(param1:ButtonLegendEvent = null) : void
      {
         GarageComplex.GoToState_CarSelect();
         if(this.m_buttonLegend)
         {
            this.m_buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,this.backRowEditHandle);
         }
         if(param1)
         {
            param1.stopImmediatePropagation();
         }
      }
      
      protected function backSlotFocusHandle(param1:ButtonLegendEvent = null) : void
      {
         LoadoutSets.UpdatePreviewLoadout();
         GarageComplex.BackOutOfState();
         if(this.m_buttonLegend)
         {
            this.m_buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,this.backSlotFocusHandle);
         }
         if(param1)
         {
            param1.stopImmediatePropagation();
         }
      }
      
      protected function backCarSwapHandle() : void
      {
         GarageComplex.GoToState_CarSelect();
      }
      
      protected function backPresetSelect() : void
      {
         GarageComplex.BackOutOfState();
      }
      
      protected function handleRandomizationComplete() : void
      {
         this.m_currentBodyBaseProductID = ProductManager.getInstance().getProductData(this.getEquippedProductForSlot(ProductManager.SLOT_BODY)).baseProductId;
         Garage.LoadUserLoadout();
         var _loc1_:PaintListView = this.m_slotView as PaintListView;
         if(_loc1_)
         {
            _loc1_.refreshUI();
         }
         this.invalidateList();
         this.allowRandomize();
      }
      
      protected function handleTutorialActive(param1:Event) : void
      {
         this.checkForFTE();
      }
      
      private function checkForFTE() : void
      {
         var _loc1_:String = null;
         var _loc2_:int = 0;
         if(Boolean(this.m_tutorialManager) && this.m_tutorialManager.getIsTutorialCheckpointActive(TutorialManager.TUTORIAL_CUSTOMIZATION))
         {
            _loc1_ = this.m_tutorialManager.getSubCheckpoint();
            switch(_loc1_)
            {
               case TutorialManager.TUTORIAL_SCP_GARAGE_CUSTOMIZE:
                  _loc2_ = Products.GetNewestProductId();
                  this.filterView.tabChildren = this.filterView.mouseEnabled = false;
                  ProductManager.getInstance().setViewProducts(this.m_tutorialManager,[_loc2_]);
                  this.m_tutorialProductData = ProductManager.getInstance().getProductData(_loc2_);
                  if(Boolean(this.m_tutorialProductData && this.m_tutorialProductData.loaded && this.m_tutorialProductData.slot != ProductManager.SLOT_PLAYER_AVATAR) && Boolean(this.m_tutorialProductData.slot != ProductManager.SLOT_PLAYER_AVATAR_BORDER) && this.m_tutorialProductData.slot != ProductManager.SLOT_PLAYERBANNER)
                  {
                     this.handleTutorialDataLoaded(null);
                  }
                  else
                  {
                     this.m_tutorialProductData.addEventListener("DataLoaded",this.handleTutorialDataLoaded);
                  }
                  break;
               case TutorialManager.TUTORIAL_SCP_GARAGE_EQUIP:
                  this.m_tutorialManager.setSubCheckpoint(TutorialManager.TUTORIAL_SCP_GARAGE_END);
                  this.filterView.setEnablePageInput();
                  break;
               case "":
                  this.m_tutorialManager.setSubCheckpoint(TutorialManager.TUTORIAL_SCP_GARAGE_OVERVIEW);
                  this.filterView.setDisablePageInput();
            }
         }
      }
      
      private function handleListDataRefresh(param1:Event) : void
      {
         if(Boolean(this.m_tutorialManager.getSubCheckpoint() == TutorialManager.TUTORIAL_SCP_GARAGE_SLOTTAB) && Boolean(this.m_tutorialProductData) && this.m_tutorialProductData.slot == this.filterView.garageSlotTabs.getActiveProductFilterSlotId())
         {
            this.filterView.setDisablePageInput();
            if(this.m_slotView is FilteredProductListView)
            {
               FilteredProductListView(this.m_slotView).tileList.removeEventListener("DataRefreshed",this.handleListDataRefresh);
            }
            this.highlightTutorialItem();
         }
      }
      
      private function handleTutorialDataLoaded(param1:Event) : void
      {
         this.filterView.setEnablePageInput();
         this.m_tutorialProductData.removeEventListener("DataLoaded",this.handleTutorialDataLoaded);
         var _loc2_:ProductSlotButton = this.filterView.garageSlotTabs.getTabByProductFilterSlotId(this.m_tutorialProductData.slot);
         if(_loc2_)
         {
            this.m_tutorialManager.setSubCheckpoint(TutorialManager.TUTORIAL_SCP_GARAGE_SLOTTAB);
         }
         else
         {
            trace("ERROR! Product Slot Tab " + this.m_tutorialProductData.slotLabel + " can not be found!! ");
            this.m_tutorialManager.clearCurrentCheckpoint(TutorialManager.TUTORIAL_CUSTOMIZATION);
         }
      }
      
      private function highlightTutorialItem() : void
      {
         var _loc8_:int = 0;
         var _loc9_:ProductItemRenderer = null;
         if(!this.m_tutorialProductData)
         {
            return;
         }
         var _loc1_:Array = ProductFilter.FilterProducts(EProductFilterType.PRODUCTFILTERTYPE_GARAGE);
         var _loc2_:int = ProductManager.getInstance().getCurrentSlot();
         var _loc3_:Boolean = GarageProductSlots.GetbCanUnequip(_loc2_);
         if(_loc3_)
         {
            _loc1_.unshift("0");
         }
         var _loc4_:int = int(_loc1_.length);
         var _loc5_:int = -1;
         var _loc6_:FilteredProductListView = this.m_slotView as FilteredProductListView;
         var _loc7_:int = 0;
         while(_loc7_ < _loc4_)
         {
            _loc8_ = int(_loc1_[_loc7_]);
            if(_loc8_ == this.m_tutorialProductData.hashId)
            {
               if(!_loc6_)
               {
                  return;
               }
               _loc6_.tileList.selectedIndex = _loc7_;
               _loc6_.tileList.validateNow();
               _loc9_ = _loc6_.tileList.getRendererAt(_loc7_,_loc6_.tileList.scrollPosition) as ProductItemRenderer;
               if(_loc9_)
               {
                  this.m_tutorialManager.setSubCheckpoint(TutorialManager.TUTORIAL_SCP_GARAGE_EQUIP);
                  ProductManager.getInstance().clearViewProducts(this.m_tutorialManager);
                  return;
               }
            }
            else if(ProductManager.getInstance().getProductData(_loc8_).baseProductId == this.m_tutorialProductData.baseProductId && _loc5_ < 0)
            {
               _loc5_ = _loc7_;
            }
            _loc7_++;
         }
         if(_loc5_ >= 0)
         {
            if(_loc6_)
            {
               _loc6_.tileList.selectedIndex = _loc5_;
               _loc6_.tileList.validateNow();
               _loc9_ = _loc6_.tileList.getRendererAt(_loc5_,_loc6_.tileList.scrollPosition) as ProductItemRenderer;
               if(_loc9_)
               {
                  this.m_tutorialManager.setSubCheckpoint(TutorialManager.TUTORIAL_SCP_GARAGE_EQUIP);
                  ProductManager.getInstance().clearViewProducts(this.m_tutorialManager);
                  return;
               }
            }
         }
         trace("ERROR!!! ITEM NOT FOUND");
         this.filterView.setEnablePageInput();
         this.m_tutorialManager.clearCurrentCheckpoint(TutorialManager.TUTORIAL_CUSTOMIZATION);
      }
   }
}

